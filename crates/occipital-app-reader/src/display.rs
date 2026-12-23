//! Memory-only display batching and the app's display polling frames.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::watch;

/// How many message calls whose text went out a projection remembers, so a
/// start the runner replays sends none of them again.
const SAID_KEPT: usize = 64;

mod closing;
mod ordered;
pub use ordered::{BlockFrame, BlockKind, OrderedBlockState};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayPartType {
    Text,
    Reasoning,
    /// The agent's message to the person, from a call of its message tool
    /// (`crate::say`), on [`MessageText`] frames only.
    Message,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayDeltaIngress {
    pub session_id: String,
    /// Taken from the runner event's `mid` field, not the provider-assigned message id.
    pub message_id: String,
    pub delta_text: String,
    pub part_type: DisplayPartType,
    /// The block's announced order, on an ordered message only.
    pub order: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayChunk {
    pub session_id: String,
    pub message_id: String,
    pub chunk: String,
    pub part_type: DisplayPartType,
    /// The block's announced order, on an ordered message only. Text of two
    /// blocks is never batched together.
    pub order: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DisplayStreamFrame {
    Display {
        #[serde(rename = "sessionID")]
        session_id: String,
        #[serde(rename = "messageID")]
        message_id: String,
        chunk: String,
        #[serde(rename = "partType")]
        part_type: DisplayPartType,
        /// The rich UI stamp of the run this text streams in, in the shape page rows
        /// carry it (`{dialect, catalogDigest}`), so the phone can draw the reply the
        /// same way live as it will once stored. Absent when the run carries none.
        #[serde(rename = "richUi", skip_serializing_if = "Option::is_none")]
        rich_ui: Option<Value>,
        /// The reply method of the step this text streams in
        /// ([`crate::reply_method`]), as its stored row will carry it, so a
        /// work note never shows as an answer while it streams. Absent when
        /// unknown.
        #[serde(rename = "replyMethod", skip_serializing_if = "Option::is_none")]
        reply_method: Option<&'static str>,
        /// The block this text belongs to, on the ordered feed only.
        #[serde(skip_serializing_if = "Option::is_none")]
        order: Option<u32>,
    },
    DisplayGap,
    DisplayEnd,
    /// A block's place in an ordered message, on the ordered feed only
    /// (`acceptOrderedFrames`).
    Block(BlockFrame),
    /// On the ordered feed only: a message announced under a `live_id` is now
    /// named by its stored `mid`, which every later frame about it carries.
    /// An app renames its live blocks, so the stored row's parts replace them
    /// by `messageID` and `order`.
    Rekey(RekeyFrame),
    /// A tool call starting or ending, sent only to readers that opted in with
    /// `acceptToolFrames`.
    Tool(Box<ToolFrame>),
    /// The newly written text of the agent's message, sent only to readers
    /// that opted in with `acceptMessageFrames`. It's a `display` frame with
    /// `partType: "message"`, so its tags draw as a reply's do.
    #[serde(rename = "display")]
    MessageText(Box<MessageText>),
    /// A live message withdrawn or frozen, for the same readers.
    Message(MessageState),
}

/// A message streamed under a `live_id`, renamed to the `mid` its host
/// stored it as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RekeyFrame {
    #[serde(rename = "sessionID")]
    pub session_id: String,
    #[serde(rename = "liveID")]
    pub live_id: String,
    #[serde(rename = "messageID")]
    pub message_id: String,
}

/// A call of the chat's message tool, while the model writes it: the text
/// newly decoded from its arguments. The app appends it to the call's live
/// message, and the stored `message` part with the same `callId` replaces that
/// once the call is answered, as a stored reply replaces its live words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageText {
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// The runner's `mid` for the call's message, or its `live_id` while unstored.
    #[serde(rename = "messageID")]
    pub message_id: String,
    #[serde(rename = "partType")]
    pub part_type: DisplayPartType,
    /// The key the stored message gives the call's part, when the runner names it.
    #[serde(rename = "partKey", skip_serializing_if = "Option::is_none")]
    pub part_key: Option<String>,
    #[serde(rename = "callId")]
    pub call_id: String,
    /// Known only once the call went to its tool, so usually absent while its
    /// text streams.
    #[serde(rename = "callKey", skip_serializing_if = "Option::is_none")]
    pub call_key: Option<String>,
    pub chunk: String,
    /// The running run's rich UI stamp, as reply text frames carry it.
    #[serde(rename = "richUi", skip_serializing_if = "Option::is_none")]
    pub rich_ui: Option<Value>,
    /// The running step's reply method, as reply text frames carry it.
    #[serde(rename = "replyMethod", skip_serializing_if = "Option::is_none")]
    pub reply_method: Option<&'static str>,
    /// The call's block, on the ordered feed only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
}

/// What became of a live message that won't be completed live.
///
/// - `withdrawn`: the call ended without an answer or failed, its arguments
///   started again, or the live view was reset: no message was sent from this
///   text, so the app drops it, and the stored row shows what happened.
/// - `frozen`: chunks were lost (`display_gap`), so the text shown is a correct
///   prefix that won't grow: the app keeps it until the stored part replaces
///   it.
///
/// A gap or reset reaches these readers as a `display_gap` frame, which drops
/// the live reply words; it doesn't touch message text, which follows only
/// these frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageState {
    #[serde(rename = "callId")]
    pub call_id: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub withdrawn: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub frozen: bool,
    /// The call's block, on the ordered feed only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
    /// The call's message, as its text frames name it (`messageID`). A model
    /// may reuse a call id in a later message, so the id alone doesn't say
    /// which message's text this is. On the ordered feed a block is named by
    /// its message and order together.
    #[serde(rename = "messageID", skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
}

/// A live message on a baseline: its text so far.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LiveMessageText {
    #[serde(rename = "messageID")]
    pub message_id: String,
    #[serde(rename = "partKey", skip_serializing_if = "Option::is_none")]
    pub part_key: Option<String>,
    #[serde(rename = "callId")]
    pub call_id: String,
    #[serde(rename = "callKey", skip_serializing_if = "Option::is_none")]
    pub call_key: Option<String>,
    pub text: String,
    #[serde(rename = "richUi", skip_serializing_if = "Option::is_none")]
    pub rich_ui: Option<Value>,
    #[serde(rename = "replyMethod", skip_serializing_if = "Option::is_none")]
    pub reply_method: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub frozen: bool,
}

/// Where a tool call is, on its live frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolPhase {
    Running,
    Answered,
    Unanswered,
}

/// A tool call's live state. Each member follows the rule of the stored tool
/// part with the same name, so a running row and its stored row carry the same
/// `callId`, `callKey`, `schemaPin` and `input`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolFrame {
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// The runner's `mid` for the call's message, as text frames carry it.
    #[serde(rename = "messageID")]
    pub message_id: String,
    #[serde(rename = "callId")]
    pub call_id: String,
    pub tool: String,
    pub phase: ToolPhase,
    #[serde(rename = "callKey", skip_serializing_if = "Option::is_none")]
    pub call_key: Option<String>,
    #[serde(rename = "schemaPin", skip_serializing_if = "Option::is_none")]
    pub schema_pin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    #[serde(
        rename = "inputTruncatedFields",
        skip_serializing_if = "Option::is_none"
    )]
    pub input_truncated_fields: Option<Vec<String>>,
    #[serde(rename = "startedAtMs", skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    #[serde(rename = "finishedAtMs", skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    #[serde(rename = "isError", skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
    /// Why the call ended without an answer, as the stored part's `unanswered`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unanswered: Option<String>,
    /// The answer's size in bytes, on an end frame.
    #[serde(rename = "outputBytes", skip_serializing_if = "Option::is_none")]
    pub output_bytes: Option<u64>,
    /// The computer's time when the reply or notice carrying this frame was
    /// built, so an app can count a running call's time without trusting its own
    /// clock to match the computer's. Set as the frame is served, never stored.
    #[serde(rename = "asOfMs", skip_serializing_if = "Option::is_none")]
    pub as_of_ms: Option<u64>,
    /// The call's block, on the ordered feed only, when its message is ordered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<u32>,
}

impl ToolFrame {
    /// The running frame for a started call of `session_id`. The row's `input` is
    /// projected only for a call that names its tool version, as a stored part's is.
    pub fn running(session_id: &str, start: crate::display_events::ToolStart) -> Self {
        let projection = start
            .schema_pin
            .as_ref()
            .and(start.arguments.as_ref())
            .and_then(crate::tool_input::project);
        let (input, input_truncated_fields) = match projection {
            Some(projection) => (Some(projection.input), Some(projection.truncated_fields)),
            None => (None, None),
        };
        Self {
            session_id: session_id.to_owned(),
            message_id: start.mid,
            call_id: start.call_id,
            tool: start.tool,
            phase: ToolPhase::Running,
            call_key: start.call_key,
            schema_pin: start.schema_pin,
            input,
            input_truncated_fields,
            started_at_ms: start.started_at,
            finished_at_ms: None,
            is_error: false,
            unanswered: None,
            output_bytes: None,
            as_of_ms: None,
            order: None,
        }
    }

    /// This running call's end frame. `ok` and `error` are answers; any other
    /// outcome is the reason the call went unanswered, kept as the runner wrote it.
    fn ended(&self, end: &crate::display_events::ToolEnd) -> Self {
        let mut frame = self.clone();
        frame.finished_at_ms = end.finished_at;
        frame.output_bytes = end.output_bytes;
        match end.outcome.as_str() {
            "ok" => frame.phase = ToolPhase::Answered,
            "error" => {
                frame.phase = ToolPhase::Answered;
                frame.is_error = true;
            }
            reason => {
                frame.phase = ToolPhase::Unanswered;
                frame.unanswered = Some(reason.to_owned());
            }
        }
        frame
    }
}

impl From<DisplayChunk> for DisplayStreamFrame {
    fn from(value: DisplayChunk) -> Self {
        Self::Display {
            session_id: value.session_id,
            message_id: value.message_id,
            chunk: value.chunk,
            part_type: value.part_type,
            rich_ui: None,
            reply_method: None,
            order: None,
        }
    }
}

/// What the live words of a run carry beside their text: how they draw (its
/// rich UI stamp, in the shape page rows carry it) and how the reply was
/// meant to reach the person (its reply method). A run's start sets both, a
/// plan applied inside the run changes either between two steps, and its end
/// clears both, so a later run never inherits them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunStamps {
    pub rich_ui: Option<Value>,
    pub reply_method: Option<&'static str>,
}

/// A display frame stamped by the memory-only polling ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SequencedDisplayFrame {
    pub seq: u64,
    pub frame: DisplayStreamFrame,
}

/// Why a display read cannot offer a cursor or current display state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayReadAbsent {
    NoRingAttached,
    RingQuiet,
}

/// The oldest retained display sequence after a polling cursor falls behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct DisplayWindowExpired {
    #[serde(rename = "oldestSeq")]
    pub oldest_seq: u64,
}

/// Read-only reply from the display polling ring.
///
/// `frame` is a cold-read baseline with the current accumulated display text.
/// Incremental reads carry the original coalesced frames, while an expired cursor
/// deliberately omits `frames` so a consumer cannot mistake a partial window for
/// a contiguous stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum DisplayReadReply {
    Absent {
        absent: DisplayReadAbsent,
    },
    Baseline {
        seq: u64,
        frame: DisplayStreamFrame,
        /// For a reader that accepts tool frames: a running frame for each call
        /// still in flight, in the order they started.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tools: Vec<ToolFrame>,
        /// For a reader that accepts message frames: each message still being
        /// written, in the order they began.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        messages: Vec<LiveMessageText>,
        /// For an ordered reader: each live block of the unstored ordered
        /// messages, in order. Its `frame` is then a gap, and `tools` holds
        /// only the running calls of stored messages.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        blocks: Vec<OrderedBlockState>,
    },
    Incremental {
        seq: u64,
        frames: Vec<SequencedDisplayFrame>,
    },
    Expired {
        seq: u64,
        #[serde(rename = "windowExpired")]
        window_expired: DisplayWindowExpired,
    },
}

/// A bounded, non-consuming display-only view over a session's live events.
///
/// Phone polling owns its cursor and must be repeatable. Keeping these frames
/// separate means one reader never consumes another reader's display state.
#[derive(Debug)]
pub struct DisplayRing {
    capacity: usize,
    frames: VecDeque<SequencedDisplayFrame>,
    current: Option<DisplayStreamFrame>,
    next_seq: u64,
}

impl DisplayRing {
    pub fn new(capacity: usize) -> Self {
        debug_assert!(capacity > 0);
        Self {
            capacity,
            frames: VecDeque::with_capacity(capacity),
            current: None,
            next_seq: 0,
        }
    }

    /// Store and number `frame`. Returns false for a gap that wasn't stored.
    pub fn push(&mut self, frame: DisplayStreamFrame) -> bool {
        // A gap tells a reader to drop the live text and calls it shows. A second gap
        // with nothing shown since tells it nothing more, so it isn't stored or
        // numbered: a run's start, which resets the display several times before any
        // text, reaches the reader as one gap.
        if matches!(frame, DisplayStreamFrame::DisplayGap)
            && matches!(
                self.frames.back().map(|last| &last.frame),
                Some(DisplayStreamFrame::DisplayGap)
            )
        {
            return false;
        }
        // A baseline's `frame` is the live reply text; tool and message frames
        // reach a baseline as its running calls and live messages instead.
        if !matches!(
            frame,
            DisplayStreamFrame::Tool(_)
                | DisplayStreamFrame::MessageText(_)
                | DisplayStreamFrame::Message(_)
        ) {
            self.update_current(&frame);
        }
        self.next_seq = self
            .next_seq
            .checked_add(1)
            .expect("display polling sequence exhausted");
        if self.frames.len() == self.capacity {
            self.frames.pop_front();
        }
        self.frames.push_back(SequencedDisplayFrame {
            seq: self.next_seq,
            frame,
        });
        true
    }

    fn update_current(&mut self, frame: &DisplayStreamFrame) {
        if let (
            Some(DisplayStreamFrame::Display {
                session_id,
                message_id,
                chunk,
                part_type,
                rich_ui,
                reply_method,
                order,
            }),
            DisplayStreamFrame::Display {
                session_id: next_session,
                message_id: next_message,
                chunk: next,
                part_type: next_type,
                rich_ui: stamp,
                reply_method: method,
                order: next_order,
            },
        ) = (&mut self.current, frame)
        {
            if session_id == next_session
                && message_id == next_message
                && part_type == next_type
                && order == next_order
            {
                chunk.push_str(next);
                rich_ui.clone_from(stamp);
                *reply_method = *method;
                return;
            }
        }
        self.current = Some(frame.clone());
    }

    pub fn read(&self, since_seq: Option<u64>) -> DisplayReadReply {
        if self.frames.is_empty() {
            return DisplayReadReply::Absent {
                absent: DisplayReadAbsent::RingQuiet,
            };
        }
        let Some(since_seq) = since_seq else {
            // Only tool frames set no text: the baseline then shows none.
            return DisplayReadReply::Baseline {
                seq: self.next_seq,
                frame: self
                    .current
                    .clone()
                    .unwrap_or(DisplayStreamFrame::DisplayGap),
                tools: Vec::new(),
                messages: Vec::new(),
                blocks: Vec::new(),
            };
        };
        let oldest_seq = self
            .frames
            .front()
            .map(|frame| frame.seq)
            .expect("current display frame is retained");
        if since_seq > self.next_seq || since_seq.saturating_add(1) < oldest_seq {
            return DisplayReadReply::Expired {
                seq: self.next_seq,
                window_expired: DisplayWindowExpired { oldest_seq },
            };
        }
        DisplayReadReply::Incremental {
            seq: self.next_seq,
            frames: self
                .frames
                .iter()
                .filter(|frame| frame.seq > since_seq)
                .cloned()
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayTimer {
    pub session_id: String,
    pub message_id: String,
    generation: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DisplayPush {
    pub flushed: Vec<DisplayChunk>,
    pub timer: Option<DisplayTimer>,
}

#[derive(Debug)]
struct PendingDisplay {
    chunk: String,
    part_type: DisplayPartType,
    order: Option<u32>,
    generation: u64,
    ordinal: u64,
}

#[derive(Debug, Default)]
struct DisplayBatchState {
    pending: HashMap<(String, String), PendingDisplay>,
    next_generation: u64,
    next_ordinal: u64,
}

/// Coalesces display text without observing clocks or touching durable state. The caller owns
/// the 300 ms tick and uses its generation token to prevent an old timer from flushing a
/// newer batch after a completion-triggered drain.
#[derive(Debug, Default)]
pub struct DisplayBatcher {
    state: Mutex<DisplayBatchState>,
}

impl DisplayBatcher {
    pub fn push(&self, delta: DisplayDeltaIngress) -> DisplayPush {
        if delta.delta_text.is_empty() {
            return DisplayPush::default();
        }
        let key = (delta.session_id.clone(), delta.message_id.clone());
        let mut state = self.state.lock().expect("display batcher poisoned");
        if let Some(pending) = state.pending.get_mut(&key) {
            if pending.part_type == delta.part_type && pending.order == delta.order {
                pending.chunk.push_str(&delta.delta_text);
                return DisplayPush::default();
            }
        }

        let flushed = state
            .pending
            .remove(&key)
            .map(|pending| chunk_from_pending(&key, pending))
            .into_iter()
            .collect();
        state.next_generation = state.next_generation.saturating_add(1);
        state.next_ordinal = state.next_ordinal.saturating_add(1);
        let generation = state.next_generation;
        let ordinal = state.next_ordinal;
        state.pending.insert(
            key,
            PendingDisplay {
                chunk: delta.delta_text,
                part_type: delta.part_type,
                order: delta.order,
                generation,
                ordinal,
            },
        );
        DisplayPush {
            flushed,
            timer: Some(DisplayTimer {
                session_id: delta.session_id,
                message_id: delta.message_id,
                generation,
            }),
        }
    }

    pub fn take_if_current(&self, timer: &DisplayTimer) -> Option<DisplayChunk> {
        let key = (timer.session_id.clone(), timer.message_id.clone());
        let mut state = self.state.lock().expect("display batcher poisoned");
        if state.pending.get(&key)?.generation != timer.generation {
            return None;
        }
        state
            .pending
            .remove(&key)
            .map(|pending| chunk_from_pending(&key, pending))
    }

    pub fn drain_session(&self, session_id: &str) -> Vec<DisplayChunk> {
        let mut state = self.state.lock().expect("display batcher poisoned");
        let keys = state
            .pending
            .keys()
            .filter(|(pending_session, _)| pending_session == session_id)
            .cloned()
            .collect::<Vec<_>>();
        let mut pending = keys
            .into_iter()
            .filter_map(|key| state.pending.remove(&key).map(|value| (key, value)))
            .collect::<Vec<_>>();
        pending.sort_by_key(|(_, value)| value.ordinal);
        pending
            .into_iter()
            .map(|(key, value)| chunk_from_pending(&key, value))
            .collect()
    }

    pub fn discard_session(&self, session_id: &str) {
        self.state
            .lock()
            .expect("display batcher poisoned")
            .pending
            .retain(|(pending_session, _), _| pending_session != session_id);
    }

    #[cfg(test)]
    pub fn pending_count(&self) -> usize {
        self.state
            .lock()
            .expect("display batcher poisoned")
            .pending
            .len()
    }
}

fn chunk_from_pending(key: &(String, String), pending: PendingDisplay) -> DisplayChunk {
    DisplayChunk {
        session_id: key.0.clone(),
        message_id: key.1.clone(),
        chunk: pending.chunk,
        part_type: pending.part_type,
        order: pending.order,
    }
}

struct DisplayProjectionState {
    display_ring: DisplayRing,
    /// The same frames as `display_ring` with each tool call's start and end among
    /// them, for readers that accept tool frames. A separate ring keeps the plain
    /// ring's sequence, and so every reply to a reader that didn't opt in, exactly as
    /// it was before tool frames existed.
    tool_ring: DisplayRing,
    /// The tool ring's frames with the agent's live messages among them, for
    /// readers that accept message frames. A call of the message tool is a
    /// message there, so its tool frames are left out.
    message_ring: DisplayRing,
    /// The ordered feed, for readers that opted in with `acceptOrderedFrames`:
    /// each block's place first, then its content with its order.
    ordered: ordered::Ordered,
    /// The calls started and not yet ended, in the order they started.
    running: Vec<ToolFrame>,
    /// The calls of the chat's message tool not yet ended.
    message_calls: Vec<String>,
    /// The messages being written, in the order they began. A call id a model
    /// used again names the newest one.
    messages: Vec<LiveSay>,
    /// The latest message calls whose text went out whole and is no longer
    /// live, as (message, call), so a start the runner replays never sends it
    /// twice. A model may use a call id again in a later message (Gemini's
    /// start over in each reply), so the id alone would hide that one.
    said: VecDeque<(String, String)>,
    display_turn_open: bool,
    display_end_emitted: bool,
    /// The running run's stamps, set when the run starts and cleared when it
    /// ends, so a later run without them never inherits them.
    stamps: RunStamps,
    /// The id of the run that started last and hasn't ended, when its start named
    /// one. An end naming another run belongs to an earlier run, which a runner
    /// can report after the next one's start, so it doesn't end this one.
    run_id: Option<String>,
    /// The message whose words are the live footer: the last one text was shown for
    /// and not yet ended.
    live: Option<LiveMessage>,
    /// Each `mid` of this run whose words were shown under a `live_id`, with that
    /// `live_id`. A message's calls start only after its host stores it, so their
    /// events name the `mid`; their frames carry the `live_id` instead, and an
    /// app gets the whole step under the one key it showed the words under.
    shown_as: HashMap<String, String>,
    /// Each message whose live words or blocks were shown under a `live_id`,
    /// as (`live_id`, `mid`), oldest first, kept past the run's end so a page
    /// can say which live message a stored row replaces. Such a message has at
    /// least one frame of its own in the rings, so half their capacity covers
    /// every one a reader can still be shown: a reader further behind gets a
    /// baseline, which drops its live words. A runner never reuses a
    /// `live_id`, so a kept rename can never name a newer message.
    renames: VecDeque<(String, String)>,
    renames_kept: usize,
    /// The word the chat's plan ends a turn with (`crate::turn_end`), as the
    /// module last read it, and the reply words held back because they could
    /// still be its closing line.
    closing_word: Option<std::sync::Arc<str>>,
    closing: closing::Holds,
}

impl DisplayProjectionState {
    /// The key frames about `mid`'s message carry: the `live_id` its words were
    /// shown under in this run, or `mid` itself.
    fn key_for(&self, mid: &str) -> String {
        self.shown_as
            .get(mid)
            .cloned()
            .unwrap_or_else(|| mid.to_owned())
    }
}

/// A call of the message tool whose text is shown as it's written.
struct LiveSay {
    call_id: String,
    /// The `mid` or `live_id` of the call's message, from its first chunk.
    message_id: String,
    part_key: Option<String>,
    call_key: Option<String>,
    reader: crate::say_text::SayText,
    /// What the reader decoded so far.
    text: String,
    /// Chunks were lost, so `text` won't grow.
    frozen: bool,
    /// The call was answered: the message went out, and `text` is whole. It
    /// stays live until its message is stored too, since only then does a page
    /// show the stored message.
    answered: bool,
    /// The call's message is stored. A page shows it as a pending message
    /// until its call is answered, but only on a row that says the call is
    /// prefrontal's `say` (`crate::say`), so the live text stays until then.
    stored: bool,
}

/// The message whose words are the live footer.
struct LiveMessage {
    /// The key its frames carry as `messageID`: the runner's `mid`, or the
    /// `live_id` a runner gives a message its host names only when storing it.
    key: String,
    /// The `mid` the runner stored a `live_id`-keyed message under. Its frames
    /// keep the `live_id` until its end, because an app hands live words over
    /// to the stored copy by matching the words under one unchanging key.
    stored_as: Option<String>,
}

impl LiveMessage {
    /// Whether `mid` names this message, by its key or the `mid` it was stored as.
    fn is(&self, mid: &str) -> bool {
        self.key == mid || self.stored_as.as_deref() == Some(mid)
    }
}

/// Per-session display state, independent of the runner's durable event stream.
pub struct DisplayProjection {
    state: Mutex<DisplayProjectionState>,
    /// A generation wakes every reader without letting readers consume each other's frames.
    display_changed: watch::Sender<u64>,
    /// This projection's identity, new for each projection and each process:
    /// its rings number frames from 0, so a cursor names a frame only together
    /// with the ring that issued it.
    ring: String,
    /// Whether the subscription feeding it orders its messages' blocks
    /// (`block_order`), fixed for the projection's life: a chat whose
    /// subscription changes mode gets a new projection, so an ordered
    /// reader's cursor never spans two modes.
    ordered: bool,
}

/// An identity no other projection has had, in this process or an earlier one:
/// the process's first clock reading and a count of the projections made since.
fn new_ring() -> String {
    static EPOCH: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let epoch = *EPOCH.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    });
    let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{epoch:x}-{made:x}")
}

impl DisplayProjection {
    pub fn new(ring_entries: usize) -> Result<Self, String> {
        std::num::NonZeroUsize::new(ring_entries)
            .map(Self::with_ring)
            .ok_or_else(|| "display ring_entries must be positive".to_string())
    }

    /// A projection keeping `ring_entries` frames, which a non-zero size can't
    /// refuse, fed by a subscription that orders its messages' blocks.
    pub fn with_ring(ring_entries: std::num::NonZeroUsize) -> Self {
        Self::with_mode(ring_entries, true)
    }

    /// [`Self::with_ring`], fed by a subscription that orders its messages'
    /// blocks (`ordered`) or one that doesn't, such as a host that can't.
    pub fn with_mode(ring_entries: std::num::NonZeroUsize, ordered: bool) -> Self {
        Self {
            ring: new_ring(),
            ordered,
            state: Mutex::new(DisplayProjectionState {
                display_ring: DisplayRing::new(ring_entries.get()),
                tool_ring: DisplayRing::new(ring_entries.get()),
                message_ring: DisplayRing::new(ring_entries.get()),
                ordered: ordered::Ordered::new(ring_entries.get()),
                running: Vec::new(),
                message_calls: Vec::new(),
                messages: Vec::new(),
                said: VecDeque::new(),
                display_turn_open: false,
                display_end_emitted: false,
                stamps: RunStamps::default(),
                run_id: None,
                live: None,
                shown_as: HashMap::new(),
                renames: VecDeque::new(),
                renames_kept: ring_entries.get() / 2,
                closing_word: None,
                closing: closing::Holds::default(),
            }),
            display_changed: watch::channel(0).0,
        }
    }

    /// Subscribe before reading so a frame arriving between a read and a wait is not lost.
    pub fn subscribe_display(&self) -> watch::Receiver<u64> {
        self.display_changed.subscribe()
    }

    /// Called after releasing the state lock; retain the generation even without receivers.
    fn signal_display_changed(&self) {
        self.display_changed
            .send_modify(|generation| *generation = generation.wrapping_add(1));
    }

    pub fn start_display(&self) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.display_turn_open = true;
        state.display_end_emitted = false;
    }

    /// A run started: open the display and stamp its text frames with the run's stamps.
    pub fn start_run(&self, stamps: RunStamps, run_id: Option<String>) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.display_turn_open = true;
        state.display_end_emitted = false;
        state.stamps = stamps;
        state.run_id = run_id;
    }

    /// A plan applied inside the running run changed its rich UI stamp: the
    /// run's later live words carry `rich_ui`. Words already shown keep the
    /// stamp they were sent with, and the run's end clears it as usual.
    pub fn change_rich_ui(&self, rich_ui: Option<Value>) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.stamps.rich_ui = rich_ui;
    }

    /// A plan applied inside the running run changed its reply method, or
    /// cleared it to unknown: the run's later live words carry `reply_method`,
    /// as the stored messages of its later steps will.
    pub fn change_reply_method(&self, reply_method: Option<&'static str>) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.stamps.reply_method = reply_method;
    }

    /// A run ended: end the display, as [`Self::end_display`] does, unless the end
    /// names a run other than the one running. That end belongs to an earlier run,
    /// so the running one keeps its stamp, its live words and its calls.
    pub fn end_run(&self, run_id: Option<&str>) {
        let state = self.state.lock().expect("display projection poisoned");
        if let (Some(running), Some(ended)) = (state.run_id.as_deref(), run_id) {
            if running != ended {
                return;
            }
        }
        self.end_locked(state);
    }

    /// The word the chat's plan ends a turn with, or none, which later reply
    /// words are held back by (`crate::turn_end`). A live event can't wait for
    /// a plan read, so the module passes the word it last read.
    pub fn set_closing_word(&self, word: Option<std::sync::Arc<str>>) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.closing_word = word;
    }

    /// The word set with [`Self::set_closing_word`].
    pub fn closing_word(&self) -> Option<std::sync::Arc<str>> {
        let state = self.state.lock().expect("display projection poisoned");
        state.closing_word.clone()
    }

    pub fn observe_display(&self, chunk: DisplayChunk) {
        let mut state = self.state.lock().expect("display projection poisoned");
        if state.display_end_emitted {
            return;
        }
        state.display_turn_open = true;
        let shown = &mut *state;
        let Some(chunk) = shown.closing.take(chunk, shown.closing_word.as_deref()) else {
            return;
        };
        state.show_text(chunk);
        drop(state);
        self.signal_display_changed();
    }

    /// Lost display text. Calls are reported on the runner's control lane, which a
    /// display gap doesn't touch, so each call still in flight is sent again after the
    /// gap that told readers to drop it. A message being written may have lost
    /// chunks, so it's frozen: what it shows is still a correct prefix.
    pub fn observe_display_gap(&self) {
        let mut state = self.state.lock().expect("display projection poisoned");
        if state.display_end_emitted {
            return;
        }
        state.display_turn_open = true;
        state.live = None;
        state.closing.clear();
        state.push_gap();
        state.freeze_messages();
        let running = state.running.clone();
        state.ordered.gap(&running);
        drop(state);
        self.signal_display_changed();
    }

    /// A block of an ordered message announced (`block_started`): only the
    /// ordered feed sends it.
    pub fn start_block(&self, session_id: &str, block: crate::display_events::BlockStart) {
        let mut state = self.state.lock().expect("display projection poisoned");
        if state.display_end_emitted {
            return;
        }
        state.display_turn_open = true;
        // A later block other than reasoning means the blocks before it
        // aren't the reply's last.
        let key = state.key_for(&block.mid);
        let released = block.kind != "reasoning" && state.release_closing(&key, Some(block.order));
        let changed = state.ordered.announce(session_id, &block) || released;
        drop(state);
        if changed {
            self.signal_display_changed();
        }
    }

    /// A call of `session_id` went to its tool. A repeated start of one call
    /// replaces the first.
    pub fn start_tool(&self, session_id: &str, start: crate::display_events::ToolStart) {
        let message = start.message;
        let (mid, order) = (start.mid.clone(), start.order);
        // A message call's whole arguments, for a runner that sends no pieces.
        let whole = start
            .arguments
            .as_ref()
            .filter(|_| message)
            .map(Value::to_string);
        let mut frame = ToolFrame::running(session_id, start);
        let mut state = self.state.lock().expect("display projection poisoned");
        frame.message_id = state.key_for(&frame.message_id);
        // Words the message held back come before its call, which shows they
        // weren't its closing line.
        state.release_closing(&frame.message_id.clone(), order);
        if message && !state.message_calls.contains(&frame.call_id) {
            state.message_calls.push(frame.call_id.clone());
        }
        if let Some(say) = state
            .messages
            .iter_mut()
            .rfind(|say| say.call_id == frame.call_id)
        {
            say.call_key.clone_from(&frame.call_key);
        }
        if message {
            state.ordered.message_call_key(
                &frame.message_id,
                &frame.call_id,
                frame.call_key.as_deref(),
            );
        }
        // A runner that streams no argument pieces (OpenCode 2) still sends a
        // message call's whole arguments when the call goes to its tool. Its
        // text shows then, as one chunk, so the message needn't wait for its
        // step to be stored. Text pieces already showed is never sent twice.
        if let Some(arguments) = whole {
            let is_this =
                |say: &LiveSay| say.call_id == frame.call_id && say.message_id == frame.message_id;
            let shown = state
                .said
                .iter()
                .any(|(message, call)| *message == frame.message_id && *call == frame.call_id)
                || state
                    .messages
                    .iter()
                    .any(|say| is_this(say) && !say.text.is_empty());
            if !shown && !state.display_end_emitted {
                if !state.messages.iter().any(is_this) {
                    state.messages.push(LiveSay {
                        call_id: frame.call_id.clone(),
                        message_id: frame.message_id.clone(),
                        part_key: None,
                        call_key: frame.call_key.clone(),
                        reader: crate::say_text::SayText::new(),
                        text: String::new(),
                        frozen: false,
                        answered: false,
                        stored: false,
                    });
                }
                state.say_text(session_id, &frame.call_id, &arguments, order);
            }
        }
        state.running.retain(|call| call.call_id != frame.call_id);
        state.running.push(frame.clone());
        if !state.message_calls.contains(&frame.call_id) {
            state.ordered.tool(frame.clone(), &mid, order);
        }
        state.push_tool(frame);
        drop(state);
        self.signal_display_changed();
    }

    /// A call ended. A call this projection never saw start, such as one already
    /// running when the session was first followed, has no live row to end: the
    /// stored page shows it. A message whose call ended without an answer, or
    /// with an error, sent nothing, so its live text is withdrawn; an answered
    /// one stays until the stored message replaces it.
    pub fn end_tool(&self, end: crate::display_events::ToolEnd) {
        let mut state = self.state.lock().expect("display projection poisoned");
        let mut changed = false;
        if let Some(index) = state
            .messages
            .iter()
            .rposition(|say| say.call_id == end.call_id)
        {
            if end.outcome != "ok" {
                let say = state.messages.remove(index);
                state.message_state(&say, true, false);
            } else if state.messages[index].stored {
                let say = state.messages.remove(index);
                state.remember_said(say);
            } else {
                state.messages[index].answered = true;
            }
            changed = true;
        }
        if let Some(index) = state
            .running
            .iter()
            .position(|call| call.call_id == end.call_id)
        {
            let frame = state.running.remove(index).ended(&end);
            if !state.message_calls.contains(&frame.call_id) {
                let mid = frame.message_id.clone();
                state.ordered.tool(frame.clone(), &mid, None);
            }
            state.push_tool(frame);
            changed = true;
        }
        state.message_calls.retain(|call| *call != end.call_id);
        drop(state);
        if changed {
            self.signal_display_changed();
        }
    }

    /// Whether `input` is one this projection shows: a chunk that begins a
    /// call of the message tool, or one of a call whose text is shown. The
    /// caller sends the live words it holds first, only then, so every other
    /// call's chunks change nothing a reader sees.
    pub fn shows_input(&self, input: &crate::display_events::ToolInput) -> bool {
        input.message
            || self
                .state
                .lock()
                .expect("display projection poisoned")
                .messages
                .iter()
                .any(|say| say.call_id == input.call_id)
    }

    /// A chunk of a call's arguments. A call of the message tool shows the text
    /// newly decoded from its arguments; a chunk that begins a call's arguments
    /// again withdraws what was shown of them and starts afresh.
    pub fn observe_input(&self, session_id: &str, input: crate::display_events::ToolInput) {
        let mut state = self.state.lock().expect("display projection poisoned");
        if state.display_end_emitted {
            return;
        }
        let mut changed = false;
        if input.tool_name.is_some() {
            let message_id = state.key_for(&input.mid);
            if let Some(index) = state
                .messages
                .iter()
                .position(|say| say.call_id == input.call_id && say.message_id == message_id)
            {
                let say = state.messages.remove(index);
                state.message_state(&say, true, false);
                changed = true;
            }
            if input.message {
                if !state.message_calls.contains(&input.call_id) {
                    state.message_calls.push(input.call_id.clone());
                }
                changed |= state.release_closing(&message_id, input.order);
                state.messages.push(LiveSay {
                    call_id: input.call_id.clone(),
                    message_id,
                    part_key: input.part.clone(),
                    call_key: None,
                    reader: crate::say_text::SayText::new(),
                    text: String::new(),
                    frozen: false,
                    answered: false,
                    stored: false,
                });
            }
        }
        changed |= state.say_text(session_id, &input.call_id, &input.delta, input.order);
        drop(state);
        if changed {
            self.signal_display_changed();
        }
    }

    /// The runner stored `mid`. When its words are the live footer, an end tells the
    /// phone they are final: it keeps them until the stored copy lands, where a gap
    /// would clear them first. The turn stays open for the run's next message. When a
    /// later message's words already replaced it, nothing is sent: the phone ends a
    /// message when the next one's text starts, and an end now would end the new one.
    pub fn end_message(&self, mid: &str) {
        let mut state = self.state.lock().expect("display projection poisoned");
        // The stored row now places the message's blocks on the ordered feed.
        let key = state.key_for(mid);
        state.closing.drop_message(&key);
        state.closing.drop_message(mid);
        let released = state.ordered.stored(mid, &key);
        // A message call of the stored message whose call was answered is now
        // on the page; one still running stays live until it is answered, for
        // a page that can't tell it's a message yet.
        for say in &mut state.messages {
            if say.message_id == key || say.message_id == mid {
                say.stored = true;
            }
        }
        let (shown, live): (Vec<LiveSay>, Vec<LiveSay>) = std::mem::take(&mut state.messages)
            .into_iter()
            .partition(|say| say.stored && say.answered);
        state.messages = live;
        for say in shown {
            state.remember_said(say);
        }
        if state.display_end_emitted || !state.live.as_ref().is_some_and(|live| live.is(mid)) {
            drop(state);
            if released {
                self.signal_display_changed();
            }
            return;
        }
        state.live = None;
        state.push_all(DisplayStreamFrame::DisplayEnd);
        drop(state);
        self.signal_display_changed();
    }

    /// The identity of this projection's rings, which ordered readers send back
    /// with a cursor (`sinceRing`).
    pub fn ring(&self) -> &str {
        &self.ring
    }

    /// Whether its subscription orders its messages' blocks.
    pub fn ordered(&self) -> bool {
        self.ordered
    }

    /// What an ordered reader is sent beside [`Self::ring`]: `ordered` frames,
    /// or `plain` ones, the frames a reader of tool and message frames gets,
    /// from a subscription that doesn't order its messages' blocks.
    pub fn mode(&self) -> &'static str {
        if self.ordered {
            "ordered"
        } else {
            "plain"
        }
    }

    /// The newest call still running, as the chat's `running` fact: `{callKey,
    /// tool, pin, startedAtMs}`, the last two when the runner named them. A
    /// call of the chat's message tool is the agent's message, never a running
    /// call, and a call without a key is one the apps can't look up.
    pub fn newest_running(&self) -> Option<Value> {
        let state = self.state.lock().expect("display projection poisoned");
        let call =
            state.running.iter().rev().find(|call| {
                call.call_key.is_some() && !state.message_calls.contains(&call.call_id)
            })?;
        let mut running = serde_json::json!({"callKey": call.call_key, "tool": call.tool});
        if let Some(pin) = &call.schema_pin {
            running["pin"] = serde_json::json!(pin);
        }
        if let Some(started) = call.started_at_ms {
            running["startedAtMs"] = serde_json::json!(started);
        }
        Some(running)
    }

    /// Of `mids`, the messages this chat showed live under a `live_id`, as
    /// (`live_id`, `mid`), oldest first.
    pub fn live_ids(&self, mids: &std::collections::HashSet<&str>) -> Vec<(String, String)> {
        self.state
            .lock()
            .expect("display projection poisoned")
            .renames
            .iter()
            .filter(|(_, mid)| mids.contains(mid.as_str()))
            .cloned()
            .collect()
    }

    /// The runner stored the message it streamed under `live_id` as `mid`. When
    /// that message's words are the live footer, `mid` becomes another name for
    /// it: [`DisplayProjection::message_key`] turns later words under `mid` back
    /// into the `live_id`, and [`DisplayProjection::end_message`] ends it by
    /// either name, the `live_id` or `mid`. Returns whether it did; when no words were shown under the
    /// `live_id`, the event is the message's start, as a reader that didn't ask
    /// for `live_id`s sees it, and the caller treats it as one. The ordered
    /// feed renames the message to `mid` and says so with a `rekey` frame.
    pub fn store_message(&self, mid: &str, live_id: &str) -> bool {
        let mut state = self.state.lock().expect("display projection poisoned");
        let rekeyed = state.ordered.rekey(mid, live_id);
        let renamed = !state.display_end_emitted
            && match state.live.as_mut().filter(|live| live.key == live_id) {
                Some(live) => {
                    live.stored_as = Some(mid.to_owned());
                    state.shown_as.insert(mid.to_owned(), live_id.to_owned());
                    true
                }
                None => false,
            };
        if rekeyed || renamed {
            state
                .renames
                .push_back((live_id.to_owned(), mid.to_owned()));
            if state.renames.len() > state.renames_kept {
                state.renames.pop_front();
            }
        }
        drop(state);
        if rekeyed {
            self.signal_display_changed();
        }
        renamed
    }

    /// The key words under `mid` are shown with: the `live_id` its words were
    /// shown under in this run, so a message's frames keep one key; otherwise
    /// `mid` itself.
    pub fn message_key(&self, mid: &str) -> String {
        self.state
            .lock()
            .expect("display projection poisoned")
            .key_for(mid)
    }

    /// The run ended or paused. A call still running gets an `unanswered`
    /// (`interrupted`) end first, so no reader shows it running for good.
    pub fn end_display(&self) {
        self.end_locked(self.state.lock().expect("display projection poisoned"));
    }

    fn end_locked(&self, mut state: std::sync::MutexGuard<'_, DisplayProjectionState>) {
        state.closing.clear();
        state.stamps = RunStamps::default();
        state.run_id = None;
        state.shown_as.clear();
        let interrupted = crate::display_events::ToolEnd {
            call_id: String::new(),
            outcome: "interrupted".to_owned(),
            output_bytes: None,
            finished_at: None,
        };
        let closed: Vec<ToolFrame> = std::mem::take(&mut state.running)
            .iter()
            .map(|call| call.ended(&interrupted))
            .collect();
        state.ordered.end_run(&closed);
        // A message still being written when its run ends was never sent.
        let any_closed = !closed.is_empty() || !state.messages.is_empty();
        for frame in closed {
            state.push_tool(frame);
        }
        state.withdraw_messages();
        // An answered message went out and stays shown until its stored
        // message replaces it, but no baseline carries it past its run's end.
        for say in std::mem::take(&mut state.messages) {
            state.remember_said(say);
        }
        state.message_calls.clear();
        if !state.display_turn_open || state.display_end_emitted {
            drop(state);
            if any_closed {
                self.signal_display_changed();
            }
            return;
        }
        state.display_turn_open = false;
        state.display_end_emitted = true;
        state.live = None;
        state.push_all(DisplayStreamFrame::DisplayEnd);
        state.ordered.ring.push(DisplayStreamFrame::DisplayEnd);
        drop(state);
        self.signal_display_changed();
    }

    /// The runner reset its display lane: the live words go, and a new turn's
    /// words can follow. Calls it already reported still run, since a reset never
    /// un-starts one (runner contract 0.8.24), so a reader of tool frames gets
    /// each again after the gap, as after a [`Self::observe_display_gap`]. Before
    /// 0.8.24 a reset cleared them too, which lost the running calls a runner
    /// replays before the snapshot's reset when a reader attaches mid-step.
    /// The messages being written are withdrawn: a call's arguments stream
    /// again only from a chunk that begins them.
    pub fn reset_display(&self) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.display_turn_open = true;
        state.display_end_emitted = false;
        state.live = None;
        state.closing.clear();
        // The words are gone, so later frames go back to the stored `mid`.
        state.shown_as.clear();
        state.push_gap();
        state.withdraw_messages();
        let running = state.running.clone();
        state.ordered.reset(&running);
        drop(state);
        self.signal_display_changed();
    }

    /// The session is followed afresh, on a new subscription or after losing one.
    /// Which calls still run is no longer known, so none is kept until the runner
    /// reports them again; the stored page shows each call's phase.
    pub fn reattach_display(&self) {
        let mut state = self.state.lock().expect("display projection poisoned");
        state.display_turn_open = true;
        state.display_end_emitted = false;
        state.live = None;
        state.closing.clear();
        state.shown_as.clear();
        state.running.clear();
        state.message_calls.clear();
        state.push_all(DisplayStreamFrame::DisplayGap);
        state.withdraw_messages();
        state.ordered.restart();
        drop(state);
        self.signal_display_changed();
    }

    /// Reads do not advance a server cursor or consume another subscriber's frames.
    pub fn display_read(&self, since_seq: Option<u64>) -> DisplayReadReply {
        self.state
            .lock()
            .expect("display projection poisoned")
            .display_ring
            .read(since_seq)
    }

    /// [`Self::display_read`] for a reader that accepts tool frames: the ring with
    /// each call's start and end, each tool frame stamped with `now_ms`.
    pub fn display_read_with_tools(&self, since_seq: Option<u64>, now_ms: u64) -> DisplayReadReply {
        let state = self.state.lock().expect("display projection poisoned");
        match state.tool_ring.read(since_seq) {
            DisplayReadReply::Baseline { seq, frame, .. } => DisplayReadReply::Baseline {
                seq,
                frame,
                tools: state
                    .running
                    .iter()
                    .map(|call| ToolFrame {
                        as_of_ms: Some(now_ms),
                        ..call.clone()
                    })
                    .collect(),
                messages: Vec::new(),
                blocks: Vec::new(),
            },
            DisplayReadReply::Incremental { seq, mut frames } => {
                for sequenced in &mut frames {
                    if let DisplayStreamFrame::Tool(frame) = &mut sequenced.frame {
                        frame.as_of_ms = Some(now_ms);
                    }
                }
                DisplayReadReply::Incremental { seq, frames }
            }
            other => other,
        }
    }

    /// [`Self::display_read`] for a reader that accepts message frames: the
    /// ring with the agent's live messages, and its calls' starts and ends when
    /// the reader accepts tool frames too. Without them, the sequence skips the
    /// numbers of the tool frames left out.
    pub fn display_read_with_messages(
        &self,
        since_seq: Option<u64>,
        now_ms: u64,
        tools: bool,
    ) -> DisplayReadReply {
        let state = self.state.lock().expect("display projection poisoned");
        match state.message_ring.read(since_seq) {
            DisplayReadReply::Baseline { seq, frame, .. } => DisplayReadReply::Baseline {
                seq,
                frame,
                tools: state
                    .running
                    .iter()
                    .filter(|call| tools && !state.message_calls.contains(&call.call_id))
                    .map(|call| ToolFrame {
                        as_of_ms: Some(now_ms),
                        ..call.clone()
                    })
                    .collect(),
                messages: state
                    .messages
                    .iter()
                    .map(|say| LiveMessageText {
                        message_id: say.message_id.clone(),
                        part_key: say.part_key.clone(),
                        call_id: say.call_id.clone(),
                        call_key: say.call_key.clone(),
                        text: say.text.clone(),
                        rich_ui: state.stamps.rich_ui.clone(),
                        reply_method: state.stamps.reply_method,
                        frozen: say.frozen,
                    })
                    .collect(),
                blocks: Vec::new(),
            },
            DisplayReadReply::Incremental { seq, mut frames } => {
                frames.retain_mut(|sequenced| match &mut sequenced.frame {
                    DisplayStreamFrame::Tool(frame) => {
                        frame.as_of_ms = Some(now_ms);
                        tools
                    }
                    _ => true,
                });
                DisplayReadReply::Incremental { seq, frames }
            }
            other => other,
        }
    }

    /// [`Self::display_read`] for an ordered reader: the ordered feed, whose
    /// baseline places every live block of the unstored ordered messages.
    pub fn display_read_ordered(&self, since_seq: Option<u64>, now_ms: u64) -> DisplayReadReply {
        let state = self.state.lock().expect("display projection poisoned");
        match state.ordered.ring.read(since_seq) {
            DisplayReadReply::Baseline { seq, .. } => {
                let (blocks, tools) = state
                    .ordered
                    .baseline(&state.running, &state.stamps, now_ms);
                DisplayReadReply::Baseline {
                    seq,
                    frame: DisplayStreamFrame::DisplayGap,
                    tools,
                    messages: Vec::new(),
                    blocks,
                }
            }
            DisplayReadReply::Incremental { seq, mut frames } => {
                for sequenced in &mut frames {
                    if let DisplayStreamFrame::Tool(frame) = &mut sequenced.frame {
                        frame.as_of_ms = Some(now_ms);
                    }
                }
                DisplayReadReply::Incremental { seq, frames }
            }
            other => other,
        }
    }

    /// The read a reader gets for the frames it accepts.
    pub fn read_frames(
        &self,
        since_seq: Option<u64>,
        now_ms: u64,
        accepts: FrameKinds,
    ) -> DisplayReadReply {
        match accepts {
            FrameKinds { ordered: true, .. } if self.ordered => {
                self.display_read_ordered(since_seq, now_ms)
            }
            // A subscription that doesn't order its messages' blocks would leave
            // an ordered reader nothing live until each message is stored, so it
            // gets the plain frames, which `mode` names. Asking for ordered
            // frames requires asking for tool and message frames too.
            FrameKinds { ordered: true, .. } => {
                self.display_read_with_messages(since_seq, now_ms, true)
            }
            FrameKinds {
                messages: true,
                tools,
                ..
            } => self.display_read_with_messages(since_seq, now_ms, tools),
            FrameKinds { tools: true, .. } => self.display_read_with_tools(since_seq, now_ms),
            _ => self.display_read(since_seq),
        }
    }
}

/// The frame kinds beyond text a reader accepts: shipped app builds end a
/// watch on a frame kind they don't know, so each kind is sent only to a
/// reader that asks for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameKinds {
    /// `acceptToolFrames`.
    pub tools: bool,
    /// `acceptMessageFrames`.
    pub messages: bool,
    /// `acceptOrderedFrames`, which needs both of the others.
    pub ordered: bool,
}

impl DisplayProjectionState {
    /// Show reply words: they make their message the live footer, and go to
    /// the ordered feed and every ring.
    fn show_text(&mut self, chunk: DisplayChunk) {
        if self
            .live
            .as_ref()
            .is_none_or(|live| live.key != chunk.message_id)
        {
            self.live = Some(LiveMessage {
                key: chunk.message_id.clone(),
                stored_as: None,
            });
        }
        self.ordered.text(&chunk, &self.stamps);
        let mut frame = DisplayStreamFrame::from(chunk);
        if let DisplayStreamFrame::Display {
            rich_ui,
            reply_method,
            ..
        } = &mut frame
        {
            rich_ui.clone_from(&self.stamps.rich_ui);
            *reply_method = self.stamps.reply_method;
        }
        self.push_all(frame);
    }

    /// Show the words `message` held back as a possible closing line, now
    /// that a call or a block of order `before` starts after them. Returns
    /// whether any were.
    fn release_closing(&mut self, message: &str, before: Option<u32>) -> bool {
        let released = self.closing.release(message, before);
        let any = !released.is_empty();
        for chunk in released {
            self.show_text(chunk);
        }
        any
    }

    /// A text, gap or end frame goes to every ring.
    fn push_all(&mut self, frame: DisplayStreamFrame) {
        self.display_ring.push(frame.clone());
        self.tool_ring.push(frame.clone());
        self.message_ring.push(frame);
    }

    /// A call's start or end goes to the tool ring, and to the message ring
    /// unless the call is a message.
    fn push_tool(&mut self, frame: ToolFrame) {
        if !self.message_calls.contains(&frame.call_id) {
            self.message_ring
                .push(DisplayStreamFrame::Tool(Box::new(frame.clone())));
        }
        self.tool_ring
            .push(DisplayStreamFrame::Tool(Box::new(frame)));
    }

    /// A gap on every ring, with the calls still in flight sent again after it
    /// on the rings that show calls.
    fn push_gap(&mut self) {
        self.display_ring.push(DisplayStreamFrame::DisplayGap);
        if self.tool_ring.push(DisplayStreamFrame::DisplayGap) {
            for call in self.running.clone() {
                self.tool_ring
                    .push(DisplayStreamFrame::Tool(Box::new(call)));
            }
        }
        if self.message_ring.push(DisplayStreamFrame::DisplayGap) {
            for call in self.running.clone() {
                if !self.message_calls.contains(&call.call_id) {
                    self.message_ring
                        .push(DisplayStreamFrame::Tool(Box::new(call)));
                }
            }
        }
    }

    fn message_state(&mut self, say: &LiveSay, withdrawn: bool, frozen: bool) {
        let state = MessageState {
            call_id: say.call_id.clone(),
            withdrawn,
            frozen,
            order: None,
            message_id: Some(say.message_id.clone()),
        };
        self.ordered.message_state(state.clone());
        self.message_ring.push(DisplayStreamFrame::Message(state));
    }

    /// Note that the message `say` is no longer live after its text went out,
    /// keeping the latest [`SAID_KEPT`].
    fn remember_said(&mut self, say: LiveSay) {
        if self.said.len() == SAID_KEPT {
            self.said.pop_front();
        }
        self.said.push_back((say.message_id, say.call_id));
    }

    /// Feed `delta`, a piece of the arguments of the message call `call_id`, to
    /// its reader, and send the text it newly decodes. Returns whether a frame
    /// was sent.
    fn say_text(
        &mut self,
        session_id: &str,
        call_id: &str,
        delta: &str,
        order: Option<u32>,
    ) -> bool {
        let stamps = self.stamps.clone();
        let Some(frame) = self
            .messages
            .iter_mut()
            .rfind(|say| say.call_id == call_id && !say.frozen && !say.answered)
            .and_then(|say| {
                let chunk = say.reader.feed(delta);
                if chunk.is_empty() {
                    return None;
                }
                say.text.push_str(&chunk);
                Some(MessageText {
                    session_id: session_id.to_owned(),
                    message_id: say.message_id.clone(),
                    part_type: DisplayPartType::Message,
                    part_key: say.part_key.clone(),
                    call_id: say.call_id.clone(),
                    call_key: say.call_key.clone(),
                    chunk,
                    rich_ui: stamps.rich_ui,
                    reply_method: stamps.reply_method,
                    order: None,
                })
            })
        else {
            return false;
        };
        self.display_turn_open = true;
        self.ordered.message_text(frame.clone(), order);
        self.message_ring
            .push(DisplayStreamFrame::MessageText(Box::new(frame)));
        true
    }

    /// Freeze each message being written: its text keeps showing, and grows
    /// no more. An answered message is whole, so it is left as it is.
    fn freeze_messages(&mut self) {
        let mut messages = std::mem::take(&mut self.messages);
        for say in messages
            .iter_mut()
            .filter(|say| !say.frozen && !say.answered)
        {
            say.frozen = true;
            self.message_state(say, false, true);
        }
        self.messages = messages;
    }

    /// Withdraw each message being written. An answered message went out, so
    /// it stays until its stored message shows it.
    fn withdraw_messages(&mut self) {
        let (answered, open): (Vec<LiveSay>, Vec<LiveSay>) = std::mem::take(&mut self.messages)
            .into_iter()
            .partition(|say| say.answered);
        self.messages = answered;
        for say in open {
            self.message_state(&say, true, false);
        }
    }
}

/// The computer's time in Unix milliseconds, as tool frames are stamped with it.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayReadError {
    pub code: &'static str,
    pub message: String,
}

impl DisplayReadError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "invalid_request",
            message: message.into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DisplayReadRequest<'a> {
    pub session: &'a str,
    pub since_seq: Option<u64>,
    /// `acceptToolFrames`: the reader draws tool frames. Without it a reader never
    /// sees one, since shipped phone builds end a watch on a frame kind they don't
    /// know.
    pub accept_tool_frames: bool,
    /// `acceptMessageFrames`: the reader draws the agent's messages as they're
    /// written (`MessageText` and `MessageState` frames).
    pub accept_message_frames: bool,
    /// `acceptOrderedFrames`: the reader places every live block by its order
    /// and draws only ordered messages live (`display::ordered`). It needs
    /// the two flags above, since calls and messages are blocks of the order.
    pub accept_ordered_frames: bool,
    /// `sinceRing`: the `ring` of the reply `since_seq` came from, which an
    /// ordered reader sends with its cursor. A cursor from another ring, such
    /// as one from before a restart, is answered `windowExpired`.
    pub since_ring: Option<&'a str>,
}

impl<'a> DisplayReadRequest<'a> {
    pub fn parse(params: &'a serde_json::Value) -> Result<Self, DisplayReadError> {
        let object = params.as_object().ok_or_else(|| {
            DisplayReadError::invalid("session.display_read params must be an object")
        })?;
        const AMBIENT_CALLER_KEYS: [&str; 3] = ["harness", "sessionId", "callerDirectory"];
        for key in object.keys() {
            if key != "session"
                && key != "sinceSeq"
                && key != "acceptToolFrames"
                && key != "acceptMessageFrames"
                && key != "acceptOrderedFrames"
                && key != "sinceRing"
                && !AMBIENT_CALLER_KEYS.contains(&key.as_str())
            {
                return Err(DisplayReadError::invalid(format!(
                    "session.display_read has unknown parameter '{key}'"
                )));
            }
        }
        let session = object
            .get("session")
            .and_then(serde_json::Value::as_str)
            .filter(|session| !session.is_empty())
            .ok_or_else(|| {
                DisplayReadError::invalid(
                    "session.display_read requires non-empty string 'session'",
                )
            })?;
        let since_seq = match object.get("sinceSeq") {
            None => None,
            Some(value) => Some(value.as_u64().ok_or_else(|| {
                DisplayReadError::invalid(
                    "session.display_read sinceSeq must be an unsigned integer when present, not null",
                )
            })?),
        };
        let flag = |name: &str| match object.get(name) {
            None => Ok(false),
            Some(value) => value.as_bool().ok_or_else(|| {
                DisplayReadError::invalid(format!(
                    "session.display_read {name} must be a boolean when present"
                ))
            }),
        };
        let accept_tool_frames = flag("acceptToolFrames")?;
        let accept_message_frames = flag("acceptMessageFrames")?;
        let accept_ordered_frames = flag("acceptOrderedFrames")?;
        if accept_ordered_frames && !(accept_tool_frames && accept_message_frames) {
            return Err(DisplayReadError::invalid(
                "acceptOrderedFrames needs acceptToolFrames and acceptMessageFrames",
            ));
        }
        let since_ring = match object.get("sinceRing") {
            None => None,
            Some(value) => Some(value.as_str().ok_or_else(|| {
                DisplayReadError::invalid("session.display_read sinceRing must be a string")
            })?),
        };
        Ok(Self {
            session,
            since_seq,
            accept_tool_frames,
            accept_message_frames,
            accept_ordered_frames,
            since_ring,
        })
    }

    /// The host supplies a lookup result, never a newly created projection.
    pub fn read(&self, projection: Option<&DisplayProjection>) -> DisplayReadReply {
        self.read_at(projection, now_ms())
    }

    /// [`Self::read`], stamping tool frames with `now_ms`.
    pub fn read_at(&self, projection: Option<&DisplayProjection>, now_ms: u64) -> DisplayReadReply {
        match projection {
            Some(projection) => {
                let foreign = self.accept_ordered_frames
                    && self.since_seq.is_some()
                    && self.since_ring != Some(projection.ring());
                // A cursor past the ring's end reads as expired.
                let since = if foreign {
                    Some(u64::MAX)
                } else {
                    self.since_seq
                };
                projection.read_frames(since, now_ms, self.accepts())
            }
            None => DisplayReadReply::Absent {
                absent: DisplayReadAbsent::NoRingAttached,
            },
        }
    }

    /// The frame kinds the reader asked for.
    pub fn accepts(&self) -> FrameKinds {
        FrameKinds {
            tools: self.accept_tool_frames,
            messages: self.accept_message_frames,
            ordered: self.accept_ordered_frames,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(text: &str, part_type: DisplayPartType) -> DisplayDeltaIngress {
        DisplayDeltaIngress {
            session_id: "ses".into(),
            message_id: "msg".into(),
            delta_text: text.into(),
            part_type,
            order: None,
        }
    }

    /// Gaps in a row with nothing shown between them reach the reader as one; a gap after
    /// shown text is still stored.
    #[test]
    fn consecutive_gaps_are_stored_once() {
        let mut ring = DisplayRing::new(16);
        for _ in 0..9 {
            ring.push(DisplayStreamFrame::DisplayGap);
        }
        let DisplayReadReply::Incremental { seq, frames } = ring.read(Some(0)) else {
            panic!("not incremental");
        };
        assert_eq!(seq, 1);
        assert_eq!(frames.len(), 1);
        ring.push(DisplayStreamFrame::Display {
            session_id: "ses".into(),
            message_id: "msg".into(),
            chunk: "text".into(),
            part_type: DisplayPartType::Text,
            rich_ui: None,
            reply_method: None,
            order: None,
        });
        ring.push(DisplayStreamFrame::DisplayGap);
        ring.push(DisplayStreamFrame::DisplayGap);
        let DisplayReadReply::Incremental { seq, frames } = ring.read(Some(1)) else {
            panic!("not incremental");
        };
        assert_eq!(seq, 3);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].frame, DisplayStreamFrame::DisplayGap);
    }

    #[test]
    fn batcher_concatenates_and_stale_timer_cannot_flush_a_completion_successor() {
        let batcher = DisplayBatcher::default();
        let first_timer = batcher
            .push(delta("hel", DisplayPartType::Text))
            .timer
            .unwrap();
        assert_eq!(
            batcher.push(delta("lo", DisplayPartType::Text)),
            DisplayPush::default()
        );
        assert_eq!(batcher.drain_session("ses")[0].chunk, "hello");

        let next_timer = batcher
            .push(delta("new", DisplayPartType::Text))
            .timer
            .unwrap();
        assert!(batcher.take_if_current(&first_timer).is_none());
        assert_eq!(batcher.take_if_current(&next_timer).unwrap().chunk, "new");
    }

    #[test]
    fn part_type_change_flushes_before_starting_the_next_chunk() {
        let batcher = DisplayBatcher::default();
        batcher.push(delta("why", DisplayPartType::Reasoning));
        let pushed = batcher.push(delta("answer", DisplayPartType::Text));
        assert_eq!(pushed.flushed[0].chunk, "why");
        assert_eq!(pushed.flushed[0].part_type, DisplayPartType::Reasoning);
        assert_eq!(batcher.pending_count(), 1);
    }

    fn chunk(text: &str) -> DisplayChunk {
        DisplayChunk {
            session_id: "ses_1".into(),
            message_id: "msg_1".into(),
            chunk: text.into(),
            part_type: DisplayPartType::Text,
            order: None,
        }
    }

    #[tokio::test]
    async fn two_display_waiters_both_wake_on_one_observe_display() {
        let projection = DisplayProjection::new(16).unwrap();
        let waiters: Vec<_> = (0..2)
            .map(|_| {
                let mut receiver = projection.subscribe_display();
                tokio::spawn(async move {
                    receiver.changed().await.expect("display sender alive");
                    *receiver.borrow_and_update()
                })
            })
            .collect();
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        assert!(waiters.iter().all(|waiter| !waiter.is_finished()));
        projection.observe_display(chunk("hello"));
        for waiter in waiters {
            let generation = tokio::time::timeout(std::time::Duration::from_secs(5), waiter)
                .await
                .expect("display waiter woke")
                .expect("display waiter task");
            assert_eq!(generation, 1);
        }
    }

    fn assert_signalled(receiver: &mut watch::Receiver<u64>, what: &str) {
        assert!(
            receiver.has_changed().unwrap(),
            "{what} did not signal display subscribers"
        );
        receiver.borrow_and_update();
    }

    #[test]
    fn every_display_ring_change_advances_the_display_signal() {
        let projection = DisplayProjection::new(16).unwrap();
        let mut receiver = projection.subscribe_display();
        projection.observe_display(chunk("a"));
        assert_signalled(&mut receiver, "observe_display");
        projection.observe_display_gap();
        assert_signalled(&mut receiver, "observe_display_gap");
        projection.end_display();
        assert_signalled(&mut receiver, "end_display");
        projection.reattach_display();
        assert_signalled(&mut receiver, "reattach_display");
        projection.start_display();
        receiver.borrow_and_update();
        projection.end_display();
        assert_signalled(&mut receiver, "run end closing the display turn");
    }

    /// From a subscription that doesn't order its messages' blocks, an ordered
    /// reader gets the frames a reader of tool and message frames gets, so its
    /// words stream; from one that does, it gets the ordered feed, where an
    /// unannounced message's words wait for its stored row.
    #[test]
    fn an_ordered_reader_of_a_plain_view_gets_the_plain_frames() {
        let ordered = FrameKinds {
            tools: true,
            messages: true,
            ordered: true,
        };
        let plain = FrameKinds {
            ordered: false,
            ..ordered
        };
        let entries = std::num::NonZeroUsize::new(16).unwrap();
        let view = DisplayProjection::with_mode(entries, false);
        assert_eq!((view.ordered(), view.mode()), (false, "plain"));
        view.start_display();
        view.observe_display(chunk("hello"));
        let read = view.read_frames(None, 1, ordered);
        assert_eq!(read, view.read_frames(None, 1, plain));
        assert!(
            serde_json::to_string(&read).unwrap().contains("hello"),
            "{read:?}"
        );

        let view = DisplayProjection::with_mode(entries, true);
        assert_eq!((view.ordered(), view.mode()), (true, "ordered"));
        view.start_display();
        view.observe_display(chunk("hello"));
        let read = view.read_frames(None, 1, ordered);
        assert!(
            !serde_json::to_string(&read).unwrap().contains("hello"),
            "{read:?}"
        );
    }

    #[test]
    fn display_calls_that_push_no_frame_do_not_signal() {
        let projection = DisplayProjection::new(16).unwrap();
        let receiver = projection.subscribe_display();
        projection.end_display();
        assert!(!receiver.has_changed().unwrap());
        projection.observe_display(chunk("a"));
        projection.end_display();
        let mut receiver = projection.subscribe_display();
        // Late chunks and gaps cannot reopen a finished turn without a start or reset.
        projection.observe_display(chunk("late"));
        projection.observe_display_gap();
        projection.end_display();
        assert!(!receiver.has_changed().unwrap());
        assert_eq!(*receiver.borrow_and_update(), 2);
    }

    #[test]
    fn display_read_contract_vectors_are_producer_real_from_a_driven_ring() {
        use crate::display_events::test_support::FakeSession;
        use serde_json::{json, Value};

        let fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/harness_display/contract_vectors.json"
        ))
        .unwrap();
        assert!(fixture["_provenance"]
            .as_str()
            .unwrap()
            .contains("Producer-real"));
        let vectors = fixture["vectors"].as_array().unwrap();
        assert_eq!(
            vectors.len(),
            6,
            "display-read vector census is contractual"
        );
        for field in [
            "absent",
            "seq",
            "frame",
            "frames",
            "windowExpired",
            "oldestSeq",
            "kind",
            "sessionID",
            "messageID",
            "chunk",
            "partType",
        ] {
            assert!(fixture["_delivery_notes"]["consumer_ping_fields"]
                .as_array()
                .unwrap()
                .contains(&json!(field)));
        }
        for vector in vectors {
            let session = vector.get("drive").map(|drive| {
                let session = FakeSession::new(drive["session"].as_str().unwrap(), drive["ringEntries"].as_u64().unwrap() as usize);
                for frame in drive["frames"].as_array().unwrap() {
                    let event_type = if frame["partType"] == "reasoning" { "reasoning_delta" } else { "text_delta" };
                    session.ingest(json!({"kind":"display","event":{"type":event_type,"mid":frame["messageID"],"delta":frame["chunk"]}}));
                    // A deterministic drain produces each fixture frame without waiting for a tick.
                    session.flush();
                }
                session
            });
            let request = DisplayReadRequest::parse(&vector["request"]).unwrap();
            let actual = request.read(session.as_ref().map(|session| session.projection.as_ref()));
            assert_eq!(
                crate::display_watch::display_body(&actual),
                serde_json::to_vec(&vector["reply"]).unwrap(),
                "producer-real reply bytes for {}",
                vector["name"]
            );
        }
    }

    #[test]
    fn display_read_is_repeatable_and_read_only_for_the_same_since_seq() {
        let projection = DisplayProjection::new(2).unwrap();
        projection.observe_display(chunk("paint"));
        let params = serde_json::json!({"session":"ses_1","sinceSeq":0});
        let request = DisplayReadRequest::parse(&params).unwrap();
        let first = request.read(Some(&projection));
        let second = request.read(Some(&projection));
        assert_eq!(first, second, "the phone, not the server, owns the cursor");
        assert!(
            matches!(first, DisplayReadReply::Incremental { seq: 1, frames } if frames.len() == 1)
        );
    }

    #[test]
    fn display_read_validates_only_the_read_keys_and_never_creates_a_ring() {
        use serde_json::json;
        for invalid in [
            json!(null),
            json!({}),
            json!({"session":""}),
            json!({"session":1}),
            json!({"session":"s","sinceSeq":null}),
            json!({"session":"s","sinceSeq":-1}),
            json!({"session":"s","sinceSeq":0.5}),
            json!({"session":"s","mystery":true}),
        ] {
            assert_eq!(
                DisplayReadRequest::parse(&invalid).unwrap_err().code,
                "invalid_request",
                "{invalid}"
            );
        }
        let params = json!({"session":"s","sinceSeq":0,"harness":"app","sessionId":"ambient","callerDirectory":"/w"});
        let request = DisplayReadRequest::parse(&params).unwrap();
        assert_eq!(
            request.read(None),
            DisplayReadReply::Absent {
                absent: DisplayReadAbsent::NoRingAttached
            }
        );
        assert!(DisplayProjection::new(0).is_err());
    }
}

#[cfg(test)]
#[test]
fn appending_a_display_batch_reuses_the_reserved_baseline_buffer() {
    let mut ring = DisplayRing::new(2);
    let frame = |chunk: &str| {
        DisplayStreamFrame::from(DisplayChunk {
            session_id: "s".into(),
            message_id: "m".into(),
            chunk: chunk.into(),
            part_type: DisplayPartType::Text,
            order: None,
        })
    };
    ring.push(frame("hello"));
    let Some(DisplayStreamFrame::Display { chunk, .. }) = ring.current.as_mut() else {
        panic!("no live text")
    };
    chunk.reserve(1024);
    let ptr = chunk.as_ptr();
    ring.push(frame(" world"));
    let Some(DisplayStreamFrame::Display { chunk, .. }) = &ring.current else {
        panic!("no live text")
    };
    assert_eq!(chunk, "hello world");
    assert_eq!(
        ptr,
        chunk.as_ptr(),
        "reallocated the prefix despite spare capacity"
    );
}
