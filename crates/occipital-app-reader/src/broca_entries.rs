//! The apps' transcript rows, built from runner `session.read` entries in one
//! shape for every runner:
//! - Broca's stored blocks are decoded here ([`rows`]), since the llm-runner
//!   contract's display projections don't cover Broca's own stored format. Ported
//!   from prefrontal at a13318fba1581db2776e91f4954744f35dbbbef6
//!   (`llm_runner_consumer::{mod,runtime,full_message}`), without runner
//!   dependencies.
//! - Runners whose stored format the contract does project (OpenCode 2, Claude
//!   Code and Pi) go through the contract's display row first ([`display_rows`]), and its
//!   parts become the same app parts.
//!
//! Every display part built from a stored content block carries that block's
//! identity, so a consumer such as Magic Context can mark parts on the phone's
//! transcript without relying on the display order:
//! - `partKey`: the runner's own key for the block. For Broca (and the Claude
//!   Code gateway, which Broca serves) that is the block's index in the stored
//!   message's `content`, written as a decimal string so the member has one type
//!   across runners; for a display-row runner it is the display row's part key.
//! - `partIndex`: the block's index in the stored message's `content`, counting
//!   every stored block, including the ones no display part shows.
//! - `callId`: on tool parts and `toolCalls` entries, the stored block's
//!   `tool_call_id`.
//!
//! A member is left out when the stored message has no value for it: the
//! placeholder row for an unreadable entry has no stored block, so its part
//! carries neither key, and a tool block without a `tool_call_id` has no
//! `callId`.
//!
//! A message another module relayed into the chat, such as a chat gateway
//! passing on a Slack message, starts with a header the runner wrote when it
//! stored the message (llm-runner §9.7.1). The header frames the text for the
//! model; the apps never show it. The read names it in an `attribution` fact,
//! which is trusted only when the stored text really starts with the contract's
//! exact header for that module. Then the header is cut from the row, and the
//! row's `origin` names the module, so the apps don't draw the message as the
//! person's own.
//!
//! A chat's older messages can be served as closed rows, in Broca's shape
//! whichever harness wrote them ([`closed_rows`]). They hold what only other
//! harnesses store: a tool's result inside its call's own message, a `user`
//! message holding only tool results, and the wrapper below.
//!
//! A message the person sends while a Claude Code turn runs is stored by
//! Claude Code inside two fixed sentences of its own, as a `system` message
//! (llm-runner §9.7.1.1). The read names the wrapper in a `host_frame` fact,
//! trusted only when the stored text is exactly those sentences around the
//! words. Then the row is the person's, with their words as its text and the
//! two sentences as host parts, so the apps draw the words as the person's
//! and the sentences as the host's.

use std::collections::{HashMap, VecDeque};

use cortexkit_role_llm_runner::archive_prunes_reasoning::{kinds, PrunedReasoning};
use cortexkit_role_llm_runner::attribution::{self, Attribution, HostFrame};
use cortexkit_role_llm_runner::display::{
    self, DisplayPart, DisplayRow, ModelFallback, ProjectionError, ProjectionFacts, RunnerEntry,
};
use cortexkit_role_llm_runner::read::{
    DisplayReasoning, HostPart, JoinedSend, ReadMessage, ReplyModel,
};
use cortexkit_role_llm_runner::serializer_profile;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::reply_method::{method as reply_method, REPLY_METHOD};
use crate::source::{ReadError, Row};

const ARGUMENT_BYTES: usize = 2_048;

/// Marks only the chat list needs, which [`crate::simple::clear_ask_marks`]
/// removes from other pages: the messages a host wrote into this one, who sent
/// each of them, the id this message was streamed under before its host named
/// it, and the model that wrote a reply.
pub const JOINED: &str = "_joined";
pub const FROM: &str = "_from";
pub const LIVE_ID: &str = "_liveId";
pub const REPLY_MODEL: &str = "_replyModel";

/// The runner's key for a stored content block.
pub const PART_KEY: &str = "partKey";
/// A part's block order, on a reply stored from an ordered message
/// (`part_orders`, runner contract 0.10.24).
pub const ORDER: &str = "order";
/// A stored content block's position in its message, counting from 0.
pub const PART_INDEX: &str = "partIndex";
/// The stored call id of a tool call, or of the call a tool result answers.
pub const CALL_ID: &str = "callId";

#[derive(Deserialize)]
struct Entry {
    mid: String,
    ordinal: Option<u64>,
    message: Message,
    #[serde(
        default,
        alias = "createdAtMs",
        alias = "created_at",
        alias = "createdAt",
        alias = "timestampMs",
        alias = "timestamp_ms"
    )]
    created_at_ms: Option<i64>,
    #[serde(default)]
    written_at: Option<i64>,
    #[serde(default, alias = "completedAtMs", alias = "completed_at")]
    completed_at_ms: Option<i64>,
    #[serde(default)]
    client_message_id: Option<String>,
    /// The run's rich UI stamp, which a runner declaring `rich_ui_stamp` adds to an
    /// assistant entry when the read asks for it. Kept raw so a malformed stamp drops
    /// only itself, never the page.
    #[serde(default)]
    rich_ui: Option<Value>,
    /// How the plan in force for the step that wrote this assistant entry
    /// told the model to answer the person, `say` or `text` (llm-runner
    /// §9.28), which a runner declaring `reply_method` adds when the read asks
    /// for it. Kept raw: a method this build doesn't know reads as unknown,
    /// and never drops the page.
    #[serde(default)]
    reply_method: Option<Value>,
    /// The calls' start and answer times, which a runner declaring
    /// `read_display_facts` adds when the read asks for them. Kept raw, as
    /// [`crate::tool_times`] reads it.
    #[serde(default)]
    tool_times: Option<Value>,
    /// The runner's own key for each stored part, in stored order: from
    /// `part_digests` when served, else from `part_keys`. A pruned part is named
    /// by its key, which a reader matches and never builds itself.
    #[serde(default)]
    part_digests: Vec<PartDigest>,
    #[serde(default)]
    part_keys: Vec<String>,
    /// The readable summary of a provider's private reasoning block, by the
    /// block's stored position: OpenAI keeps its reasoning encrypted, with a
    /// summary beside it. A runner declaring `read_display_facts` adds these
    /// when the read asks for display facts. The block itself stays private.
    #[serde(default)]
    reasoning_summaries: Vec<ReasoningSummary>,
    /// The parts of a user message the host wrote rather than the sender, by
    /// part key, which a runner adds when the read asks for display facts.
    #[serde(default)]
    host_parts: Vec<HostPart>,
    /// The model that answered in place of the one the session asked for,
    /// which a runner adds to an assistant entry when the read asks for display
    /// facts and it knows exactly (llm-runner §4.7). A malformed fact drops only
    /// itself.
    #[serde(default, deserialize_with = "lenient_fallback")]
    model_fallback: Option<ModelFallback>,
    /// Set when the runner wrote this entry itself, as it recorded doing
    /// (llm-runner §4.7): the model and the person wrote none of it. A
    /// malformed fact drops only itself.
    #[serde(default, deserialize_with = "lenient")]
    runner_entry: Option<RunnerEntry>,
    /// The order each block was announced with live, on a reply stored from an
    /// ordered message, by stored part key (llm-runner §4.2, `block_order`).
    /// A malformed fact drops only itself.
    #[serde(default, deserialize_with = "lenient_orders")]
    part_orders: Vec<PartOrder>,
    /// The names of the message's files, by stored position, on a closed row
    /// whose harness kept them. A malformed fact drops only itself.
    #[serde(default, deserialize_with = "lenient")]
    file_names: Option<Vec<FileName>>,
    /// The module that relayed this message, once its header is verified and
    /// cut. Never read from the entry itself.
    #[serde(skip)]
    origin: Option<String>,
    /// The messages a host wrapped in sentences of its own, once each wrapper
    /// is verified and split off, in stored order. Never read from the entry
    /// itself.
    #[serde(skip)]
    host_frames: Vec<FramedWords>,
    /// The id this message was streamed under before its host named it. A
    /// malformed fact drops only itself.
    #[serde(default, deserialize_with = "lenient")]
    live_id: Option<String>,
    /// The model that wrote this reply, as its runner recorded it. A malformed
    /// fact drops only itself.
    #[serde(default, deserialize_with = "lenient")]
    reply_model: Option<ReplyModel>,
    /// The sends a host wrote into this one message. A malformed fact drops
    /// only itself.
    #[serde(default, deserialize_with = "lenient")]
    joined_sends: Option<Vec<JoinedSend>>,
    /// Those sends as rows of their own, once their words are found.
    #[serde(skip)]
    joined: Vec<Value>,
}

/// One message the person sent that a host wrapped: the key of the part that
/// holds the person's words, and the wrapper's code.
struct FramedWords {
    part: String,
    code: String,
}

#[derive(Deserialize)]
struct PartDigest {
    part: String,
}

#[derive(Clone, Deserialize)]
struct PartOrder {
    part: String,
    order: u32,
}

#[derive(Deserialize)]
struct FileName {
    part: usize,
    name: String,
}

#[derive(Deserialize)]
struct ReasoningSummary {
    part: usize,
    text: String,
}

impl Entry {
    /// The order announced for the part at `stored`, whose app key is `key`:
    /// found by the runner's stored part key, else by the app key. Only a
    /// reply carries orders.
    fn order_of(&self, stored: usize, key: &str) -> Option<u32> {
        if self.message.role != "assistant" {
            return None;
        }
        let served = self.part_key(stored);
        self.part_orders
            .iter()
            .find(|fact| Some(fact.part.as_str()) == served)
            .or_else(|| self.part_orders.iter().find(|fact| fact.part == key))
            .map(|fact| fact.order)
    }

    /// The order of thinking served beside the reply, found by its own key.
    fn order_beside(&self, key: &str) -> Option<u32> {
        let mut orders = self.part_orders.iter();
        orders.find(|fact| fact.part == key).map(|fact| fact.order)
    }

    /// Gives thinking served beside the reply the order it was announced with
    /// live, so that it keeps its place when the reply is stored. The runner
    /// lists orders for stored blocks only and leaves a hole where the thinking
    /// stood. Where a hole doesn't have exactly the blocks' size, nobody can say
    /// which order is whose, and the reply loses its orders: an app takes a
    /// reply's parts either by their orders or as they stand.
    fn order_reasoning_beside(&mut self, blocks: &[DisplayReasoning]) {
        if self.part_orders.is_empty() {
            return;
        }
        let mut filled = Vec::new();
        for blocks in blocks.chunk_by(|one, next| one.before == next.before) {
            let at = blocks[0].before as usize;
            let above = at.checked_sub(1).and_then(|at| self.part_orders.get(at));
            let first = above.map_or(0, |above| above.order + 1);
            let below = self.part_orders.get(at);
            if below.is_some_and(|below| (below.order - first) as usize != blocks.len()) {
                self.part_orders.clear();
                return;
            }
            filled.extend(blocks.iter().zip(first..).map(|(block, order)| PartOrder {
                part: block.part.clone(),
                order,
            }));
        }
        self.part_orders.extend(filled);
    }

    /// Keep `part_orders` only as the contract allows them (llm-runner §4.2):
    /// every one of the entry's `stored` parts, named by position, listed once,
    /// in stored part order, by its key where the runner serves one, with
    /// strictly ascending orders. Anything else reads as absent, so the parts
    /// of a reply carry an order each, or none do.
    fn keep_valid_orders(&mut self, stored: impl ExactSizeIterator<Item = usize>) {
        if self.part_orders.is_empty() {
            return;
        }
        let listed = self.part_orders.len() == stored.len()
            && self
                .part_orders
                .iter()
                .zip(stored)
                .all(|(fact, at)| self.part_key(at).is_none_or(|key| key == fact.part));
        let mut parts = std::collections::HashSet::new();
        let distinct = self
            .part_orders
            .iter()
            .all(|fact| parts.insert(fact.part.as_str()));
        let ascending = self
            .part_orders
            .windows(2)
            .all(|pair| pair[0].order < pair[1].order);
        if !(listed && distinct && ascending) {
            tracing::debug!(mid = %self.mid, "ignoring part orders that break the contract");
            self.part_orders.clear();
        }
    }

    /// Name the parts of an entry in Broca's shape that serves no part keys: by
    /// the message's number less one and the block's position, `m7#0`, as the
    /// facts beside it name them (llm-runner `sealed_history.part_ids`).
    fn name_parts(&mut self) {
        let Some(message) = self.ordinal.and_then(|ordinal| ordinal.checked_sub(1)) else {
            return;
        };
        if self.part_digests.is_empty() && self.part_keys.is_empty() {
            self.part_keys = (0..self.message.content.len())
                .map(|at| format!("m{message}#{at}"))
                .collect();
        }
    }

    fn file_name(&self, stored: usize) -> Option<&str> {
        let names = self.file_names.as_deref()?;
        let named = names.iter().find(|fact| fact.part == stored)?;
        Some(named.name.as_str())
    }

    /// The runner's key for the part at `stored`, if it serves one.
    fn part_key(&self, stored: usize) -> Option<&str> {
        match self.part_digests.get(stored) {
            Some(digest) => Some(digest.part.as_str()),
            None => self.part_keys.get(stored).map(String::as_str),
        }
    }

    /// `part` as the apps get it, or `None` when they don't get it at all. The
    /// runner names the parts its host wrote by key (`host_parts`):
    /// - in a user message, text such as Claude Code's `[Request interrupted
    ///   by user]` becomes a host part, so it is never drawn as the person's
    ///   words.
    /// - in a reply, a host part is the host's own bookkeeping, such as the
    ///   empty reasoning block that records a fallback model, so it is left
    ///   out. Which model answered reaches the apps as the row's
    ///   `modelFallback`. Its words for a refused model request stay a host
    ///   part: once another turn followed, nothing else in the chat says why
    ///   this one failed.
    ///
    /// A fact on any other role is ignored.
    fn host_part(&self, part: Part, keys: &[&str]) -> Option<Part> {
        let fact = self
            .host_parts
            .iter()
            .find(|fact| keys.contains(&fact.part.as_str()));
        match (self.message.role.as_str(), fact) {
            ("assistant", Some(fact)) if fact.host_code.as_deref() != Some(REQUEST_REFUSED) => None,
            ("user" | "assistant", Some(fact)) => Some(match part {
                Part::Text(text) | Part::Injected(text) => Part::Host {
                    text,
                    code: fact.host_code.clone(),
                },
                other => other,
            }),
            _ => Some(part),
        }
    }

    /// Takes a reply that the host alone wrote for what it is, so that it ends no
    /// turn. `parts` are those the apps get.
    /// - Where a message got no answer (Claude Code's `No response requested.`): an
    ///   entry of the system with nothing in it, which no page shows.
    /// - For a refused model request: a message that holds only a note of the host,
    ///   as OpenCode's own messages are, which the list shows as an arrival.
    fn disown(&mut self, parts: &[Decoded]) {
        if self.message.role != "assistant" || self.host_parts.is_empty() {
            return;
        }
        let mut codes = self.host_parts.iter().map(|fact| fact.host_code.as_deref());
        let is_note = |decoded: &Decoded| matches!(decoded.part, Part::Host { .. });
        if !parts.is_empty() && parts.iter().all(is_note) {
            self.message.role = "user".into();
        } else if parts.is_empty() && codes.all(|code| code == Some(UNANSWERED_FILLER)) {
            self.message.role = "system".into();
        }
    }
}

#[derive(Deserialize)]
struct Message {
    role: String,
    #[serde(default)]
    content: Vec<Value>,
    #[serde(
        default,
        alias = "createdAtMs",
        alias = "created_at",
        alias = "createdAt",
        alias = "timestampMs",
        alias = "timestamp_ms"
    )]
    created_at_ms: Option<i64>,
    #[serde(default, alias = "completedAtMs", alias = "completed_at")]
    completed_at_ms: Option<i64>,
    #[serde(default)]
    client_message_id: Option<String>,
}

enum Part {
    Text(String),
    Reasoning(String),
    /// Reasoning the runner serves beside the message (`display_reasoning`),
    /// because the stored body has no place for it. The apps get a `reasoning`
    /// part like any other, but with no `partIndex`: it is no stored block.
    ReasoningBeside(String),
    Injected(String),
    /// Text the host wrote into a user message rather than the sender, with
    /// the runner's code for it when it matched a known marker. The apps get
    /// an `injected` part marked `host` (and `hostCode`), which they draw as a
    /// note or hide, and it adds nothing to the row's text: the phone draws a
    /// person's bubble from that text.
    Host {
        text: String,
        code: Option<String>,
    },
    /// A tool call. `provider_executed` marks a tool the model's provider ran
    /// itself, such as a hosted web search, so nothing on this computer ran it.
    Call {
        name: String,
        input: Value,
        provider_executed: bool,
    },
    /// A tool's answer. `content` is what the model was given as text; `media`
    /// holds a file descriptor for each picture or document the answer carried,
    /// which the apps fetch by its digest (`session.media`).
    Result {
        content: Value,
        is_error: bool,
        media: Vec<Value>,
    },
    File {
        raw: Value,
    },
    Unknown(Value),
    /// A part the runner contract couldn't show and kept with a reason, so
    /// the rest of its message still reads. The apps get a part of its own
    /// kind, `unreadable`, which an app that doesn't know it skips, and add
    /// nothing to the row's text.
    Unreadable,
}

/// A decoded content block and where it sits in the stored message. Some stored
/// blocks decode to nothing (encrypted reasoning, turn ends), so the position in
/// `Parsed::parts` is not the stored position.
struct Decoded {
    /// The block's index in the stored message's `content`.
    stored: usize,
    /// The part's `partKey`: the stored index as a decimal string for Broca, the
    /// display row's part key for a runner served through display rows.
    key: String,
    /// The stored `tool_call_id`, kept for tool calls and results only.
    call_id: Option<String>,
    part: Part,
    /// A result shown inside its call in the same row (OpenCode 2 keeps both in
    /// one stored slot), so it has no part of its own.
    folded: bool,
}

/// The code of a reply's parts that the host wrote in place of an answer.
const UNANSWERED_FILLER: &str = "unanswered_filler";
/// The code of the host's words for a model request that was refused.
const REQUEST_REFUSED: &str = "request_refused";

struct Parsed {
    entry: Entry,
    parts: Vec<Decoded>,
    /// Whether the runner writes an assistant message only once it has
    /// finished, so that its `written_at` is when it finished.
    written_when_finished: bool,
}

/// Decode a complete observed range before selecting app pages, so a tool result
/// on the following source page can still decorate its issuing call.
pub fn rows(entries: &[Value], full: bool) -> Result<Vec<Row>, ReadError> {
    rows_with_pruned_reasoning(entries, full, &[])
}

/// Project stored entries with their page's pruning metadata. Only fully pruned
/// reasoning is hidden; readable summaries and signature-only changes stay visible.
pub fn rows_with_pruned_reasoning(
    entries: &[Value],
    full: bool,
    pruned_reasoning: &[PrunedReasoning],
) -> Result<Vec<Row>, ReadError> {
    broca_rows(entries, full, pruned_reasoning, false)
}

/// The rows of a page of closed rows: older messages every runner serves in
/// Broca's shape, whichever harness wrote them (llm-runner §9.31.6). Any of them
/// may be from a harness that writes a reply before it finishes, so only a
/// served `completed_at` says when one finished.
pub fn closed_rows(
    entries: &[Value],
    full: bool,
    pruned_reasoning: &[PrunedReasoning],
) -> Result<Vec<Row>, ReadError> {
    broca_rows(entries, full, pruned_reasoning, true)
}

/// Rows from Broca's shape: Broca's own messages, or `closed` rows of any
/// harness.
fn broca_rows(
    entries: &[Value],
    full: bool,
    pruned_reasoning: &[PrunedReasoning],
    closed: bool,
) -> Result<Vec<Row>, ReadError> {
    let mut parsed = Vec::with_capacity(entries.len());
    let mut failures = HashMap::new();
    let mut why = Unreadable::default();
    for (index, raw) in entries.iter().enumerate() {
        match serde_json::from_value::<Entry>(raw.clone()) {
            Ok(mut entry) if !entry.mid.is_empty() => {
                entry.name_parts();
                let ordered = ordered_blocks(&entry.message.content, closed);
                entry.keep_valid_orders(ordered.into_iter());
                let header = relay_header(raw, &entry.message.content);
                entry.origin = header.as_ref().map(|fact| fact.module.clone());
                let frames = read_frames(raw, raw.get("attribution").is_some());
                let mut parts = Vec::new();
                for (stored, mut value) in entry.message.content.iter().cloned().enumerate() {
                    if let Some((frame, [head, words, tail])) = split_frame(&frames, stored, &value)
                    {
                        let key = stored.to_string();
                        let edge = |text: &str| Part::Host {
                            text: text.to_owned(),
                            code: Some(frame.code.clone()),
                        };
                        for (key, part) in [
                            (format!("{key}#host_frame:head"), edge(head)),
                            (key.clone(), text_part(words.to_owned())),
                            (format!("{key}#host_frame:tail"), edge(tail)),
                        ] {
                            parts.push(Decoded {
                                stored,
                                key,
                                call_id: None,
                                part,
                                folded: false,
                            });
                        }
                        entry.host_frames.push(FramedWords {
                            part: key,
                            code: frame.code.clone(),
                        });
                        continue;
                    }
                    // Match stored positions before filtering, so later parts retain their keys.
                    if pruned(&entry, stored, pruned_reasoning) {
                        continue;
                    }
                    if let Some(fact) = header.as_ref().filter(|fact| fact.part as usize == stored)
                    {
                        // A block that held only the header has nothing to show.
                        match without_header(value, fact.header_bytes as usize) {
                            Some(rest) => value = rest,
                            None => continue,
                        }
                    }
                    let call_id = tool_call_id(&value);
                    // A private reasoning block shows as reasoning only through
                    // the summary the runner serves for it.
                    let summary = entry
                        .reasoning_summaries
                        .iter()
                        .find(|summary| summary.part == stored)
                        .map(|summary| Part::Reasoning(summary.text.clone()));
                    if let Some(mut part) = decode_part(value).or(summary) {
                        // Broca's file block has no name, so a closed row
                        // names its files beside the message.
                        if let (Part::File { raw }, Some(name)) =
                            (&mut part, entry.file_name(stored))
                        {
                            raw["filename"] = json!(name);
                        }
                        let call_id = call_id
                            .filter(|_| matches!(part, Part::Call { .. } | Part::Result { .. }));
                        // Broca keys a part by its served part key, falling back
                        // to its stored position.
                        let position = stored.to_string();
                        let keys: Vec<&str> = entry
                            .part_key(stored)
                            .into_iter()
                            .chain([position.as_str()])
                            .collect();
                        let Some(part) = entry.host_part(part, &keys) else {
                            continue;
                        };
                        parts.push(Decoded {
                            stored,
                            key: stored.to_string(),
                            call_id,
                            part,
                            folded: false,
                        });
                    }
                }
                if closed {
                    fold_inline_results(&mut parts);
                }
                add_reasoning_beside(raw, &mut entry, &mut parts);
                entry.disown(&parts);
                // The words a host wrapped are the person's, whatever role the
                // host stored them under.
                if !entry.host_frames.is_empty() {
                    entry.message.role = "user".into();
                } else if closed
                    && entry.message.role == "user"
                    && !parts.is_empty()
                    && parts
                        .iter()
                        .all(|decoded| matches!(decoded.part, Part::Result { .. }))
                {
                    // Nobody typed it: a Claude Code `user` message carries a
                    // tool's answer, which is a `tool` row on every runner.
                    entry.message.role = "tool".into();
                }
                parsed.push(Some(Parsed {
                    entry,
                    parts,
                    // Broca writes an assistant message only after its step
                    // completes.
                    written_when_finished: !closed,
                }));
            }
            Ok(_) => {
                failures.insert(index, unreadable(raw, "Broca")?);
                parsed.push(None);
                why.note(raw, || "it has an empty mid".into());
            }
            Err(error) => {
                failures.insert(index, unreadable(raw, "Broca")?);
                parsed.push(None);
                why.note(raw, || format!("its entry doesn't decode: {error}"));
            }
        }
    }
    why.log("broca");
    Ok(assemble(parsed, failures, full))
}

/// A runner whose stored message bodies the runner contract turns into display
/// rows (`display::opencode_v2`, `display::anthropic_messages`, `display::pi`,
/// `display::gemini_steps`).
/// Its chats reach the apps through [`display_rows`], in the same app row shape
/// as Broca's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayProfile {
    /// OpenCode 2, on Thalamus's runner.
    OpenCode2,
    /// Claude Code, on Thalamus's runner, which stores Messages API messages.
    ClaudeCode,
    /// Pi, on Thalamus's Pi runner.
    Pi,
    /// Google's Antigravity agent, on Thalamus's runner, which stores one
    /// Gemini step per message; the step's `kind` decides its row's role.
    Antigravity,
}

impl DisplayProfile {
    fn name(self) -> &'static str {
        match self {
            Self::OpenCode2 => "OpenCode 2",
            Self::ClaudeCode => "Claude Code",
            Self::Pi => "Pi",
            Self::Antigravity => "Antigravity",
        }
    }

    /// The contract's display row for one stored body, uncut: the app's own cuts
    /// apply when the row is built, as for Broca, and an exact read keeps all.
    /// The contract itself cuts a relayed message's header, and only when the
    /// stored text carries it exactly.
    /// The contract also splits a host's wrapper from the person's words in
    /// each stored part the frames name, where the stored text carries it
    /// exactly. `frames` is empty for a relayed message (see [`read_frames`]).
    fn project(
        self,
        body: &Value,
        relay: Option<&Attribution>,
        frames: &[HostFrame],
        joined: &[JoinedSend],
    ) -> Result<DisplayRow, ProjectionError> {
        let profile = match self {
            Self::OpenCode2 => serializer_profile::OPENCODE_V2,
            Self::ClaudeCode => serializer_profile::ANTHROPIC_MESSAGES,
            Self::Pi => serializer_profile::PI,
            Self::Antigravity => serializer_profile::GEMINI_STEPS,
        };
        let facts = match relay {
            Some(relay) => ProjectionFacts::default().with_attribution(relay),
            None if !frames.is_empty() => ProjectionFacts::default().with_host_frames(frames),
            None => ProjectionFacts::default(),
        };
        if !joined.is_empty() {
            let with = facts.with_joined_sends(joined);
            // A list the contract refuses costs only itself.
            if let Ok(row) = display::project_with_facts(profile, body, None, &with) {
                return Ok(row);
            }
        }
        display::project_with_facts(profile, body, None, &facts)
    }

    /// Pi writes a message to its journal once, when the message ends, so an
    /// entry's `written_at` is when it finished. For OpenCode 2 and Claude Code
    /// that isn't established, so only a served `completed_at` says when a reply
    /// finished.
    fn written_when_finished(self) -> bool {
        matches!(self, Self::Pi)
    }
}

/// The messages a host wrote into one (`joined_sends`, llm-runner §4.2), each
/// as a small row of its own in the apps' form, with who sent it under
/// [`FROM`].
fn joined_rows(joined: &[JoinedSend], words: &[&str]) -> Vec<Value> {
    let rows = joined.iter().zip(words).map(|(sent, text)| {
        let part = json!({"type": "text", "text": text, "partIndex": sent.part,
            "partKey": sent.part.to_string()});
        let mut own = json!({"role": "user", "text": text, "parts": [part]});
        own[FROM] = json!(sent);
        if let Some(id) = &sent.client_message_id {
            own["clientMessageId"] = json!(id);
        }
        own
    });
    rows.collect()
}

/// The wrappers a read names around the person's words: the `host_frames`
/// list (llm-runner §9.7.1.1), or the single `host_frame` an older runner
/// serves, as a list of one. The contract refuses some together: both
/// members, a list naming a part twice or out of order, or either beside a
/// relay header. Refused facts read as absent, so they cost only themselves:
/// the relay header still applies, and otherwise the text stays whole.
fn read_frames(raw: &Value, relayed: bool) -> Vec<HostFrame> {
    let list = raw
        .get("host_frames")
        .map(|fact| serde_json::from_value::<Vec<HostFrame>>(fact.clone()));
    let single = raw
        .get("host_frame")
        .map(|fact| serde_json::from_value::<HostFrame>(fact.clone()));
    let frames = match (list, single) {
        (Some(Ok(list)), None) => list,
        (None, Some(Ok(single))) => vec![single],
        _ => return Vec::new(),
    };
    if attribution::check_host_frames(relayed, None, Some(&frames)).is_err() {
        return Vec::new();
    }
    frames
}

/// A read entry's members beside its message body, for a display-row runner.
#[derive(Deserialize)]
struct EntryFacts {
    /// When the host recorded the message as created, which a runner declaring
    /// `read_display_facts` serves when the read asks for display facts. It is
    /// the row's start time as recorded, even when it is later than the finish.
    #[serde(default)]
    created_at: Option<i64>,
    #[serde(default)]
    written_at: Option<i64>,
    #[serde(default, alias = "completedAtMs", alias = "completed_at")]
    completed_at_ms: Option<i64>,
    #[serde(default)]
    client_message_id: Option<String>,
    #[serde(default)]
    rich_ui: Option<Value>,
    #[serde(default)]
    reply_method: Option<Value>,
    #[serde(default)]
    tool_times: Option<Value>,
    #[serde(default)]
    part_digests: Vec<PartDigest>,
    #[serde(default)]
    part_keys: Vec<String>,
    #[serde(default)]
    host_parts: Vec<HostPart>,
    #[serde(default, deserialize_with = "lenient_fallback")]
    model_fallback: Option<ModelFallback>,
    #[serde(default, deserialize_with = "lenient")]
    runner_entry: Option<RunnerEntry>,
    #[serde(default, deserialize_with = "lenient")]
    live_id: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    reply_model: Option<ReplyModel>,
    #[serde(default, deserialize_with = "lenient_orders")]
    part_orders: Vec<PartOrder>,
}

/// A `part_orders` fact the contract's type refuses reads as absent, so it
/// costs only the parts' orders, never the message.
fn lenient_orders<'de, D>(deserializer: D) -> Result<Vec<PartOrder>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(lenient(deserializer)?.unwrap_or_default())
}

/// A `model_fallback` fact the contract's type refuses (an empty or repeated
/// id) reads as absent, so it costs only the note, never the message.
fn lenient_fallback<'de, D>(deserializer: D) -> Result<Option<ModelFallback>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    lenient(deserializer)
}

/// A fact the contract's type refuses reads as absent, so it costs only
/// itself, never the message.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// The apps' rows for the read entries of a runner whose bodies the contract
/// projects (see [`DisplayProfile`]). Each body becomes the contract's display
/// row, and the row's parts become the same app parts Broca's stored blocks do,
/// so a chat reaches the apps in one shape whichever runner hosts it:
/// - a part's `partKey` is the display row's own part key, and its `partIndex`
///   the stored slot that key names. OpenCode 2 shows a tool call and its
///   outcome as two parts of one stored slot, so they share both.
/// - a tool result folds into its call, and tool times come from the read's
///   display facts or, without them, from the projected call. A result in the
///   same row as its call has no part of its own; one in a later row, as Pi
///   stores them, shows its text on an exact read, as Broca's do.
/// - Pi's `toolResult` role is the apps' `tool` role, as on Broca. So is a
///   Claude Code `user` message holding only tool results: the Messages API
///   carries a tool's answer in a user message, but nobody typed it. A user
///   message that also has text or files stays the person's. Every other role
///   is passed on as the runner names it, except OpenCode 2's `synthetic`:
///   text OpenCode wrote in the conversation itself, which the runner contract
///   counts as host text whole. It is a `user` row whose parts are all host
///   parts, so its text is never drawn as anyone's words. A part has a code
///   only when the read's `host_parts` names it with one, as for the fixed
///   texts OpenCode writes to make the model go on after an interruption.
///
/// An entry whose body doesn't project stays visible as the unreadable
/// placeholder, as on Broca.
pub fn display_rows(
    entries: &[Value],
    full: bool,
    profile: DisplayProfile,
    pruned_reasoning: &[PrunedReasoning],
) -> Result<Vec<Row>, ReadError> {
    let mut parsed = Vec::with_capacity(entries.len());
    let mut failures = HashMap::new();
    let mut why = Unreadable::default();
    let mut not_shown = NotShown::default();
    for (index, raw) in entries.iter().enumerate() {
        let relay = raw
            .get("attribution")
            .and_then(|fact| serde_json::from_value::<Attribution>(fact.clone()).ok());
        let frames = read_frames(raw, relay.is_some());
        let joined = raw
            .get("joined_sends")
            .and_then(|fact| serde_json::from_value::<Vec<JoinedSend>>(fact.clone()).ok())
            .unwrap_or_default();
        let projected = profile.project(&raw["message"], relay.as_ref(), &frames, &joined);
        let facts = serde_json::from_value::<EntryFacts>(raw.clone());
        let mid = raw["mid"].as_str().filter(|mid| !mid.is_empty());
        let (mut row, facts, mid) = match (projected, facts, mid) {
            (Ok(row), Ok(facts), Some(mid)) => (row, facts, mid),
            (projected, facts, _) => {
                failures.insert(index, unreadable(raw, profile.name())?);
                parsed.push(None);
                why.note(raw, || match (projected, facts) {
                    (Err(error), _) => format!("its body doesn't project: {}", error.message),
                    (_, Err(error)) => format!("its display facts don't decode: {error}"),
                    _ => "it has no mid".into(),
                });
                continue;
            }
        };
        let (_, ordinal) = identity(raw, profile.name())?;
        let joined = row
            .joined_send_words(None)
            .map(|words| joined_rows(&row.joined_sends, &words))
            .unwrap_or_default();
        // Set only when the contract verified the header and cut it.
        let relayed = row.attribution.take();
        // The frames the contract verified and split off: the row is then the
        // person's, with each wrapper as host parts. Projected without the
        // runner's own part keys, a stored part is keyed by its position, so
        // a frame's words are the part keyed by the frame's `part`.
        let framed: Vec<FramedWords> = row
            .host_frames
            .take()
            .unwrap_or_default()
            .into_iter()
            .map(|fact| FramedWords {
                part: fact.part.to_string(),
                code: fact.code,
            })
            .collect();
        let tool_times = facts.tool_times.or_else(|| projected_tool_times(&row));
        let only_results = !row.parts.is_empty()
            && row
                .parts
                .iter()
                .all(|part| matches!(part, DisplayPart::ToolResult(_)));
        let synthetic = profile == DisplayProfile::OpenCode2 && row.role == "synthetic";
        let role = match (profile, row.role.as_str()) {
            (_, "toolResult") => "tool".to_owned(),
            (DisplayProfile::ClaudeCode, "user") if only_results => "tool".to_owned(),
            _ if synthetic => "user".to_owned(),
            (_, role) => role.to_owned(),
        };
        let mut entry = Entry {
            mid: mid.to_owned(),
            ordinal,
            message: Message {
                role,
                content: Vec::new(),
                created_at_ms: None,
                completed_at_ms: None,
                client_message_id: None,
            },
            created_at_ms: facts.created_at,
            written_at: facts.written_at,
            completed_at_ms: facts.completed_at_ms,
            client_message_id: facts.client_message_id.or(row.client_message_id),
            rich_ui: facts.rich_ui.or_else(|| {
                row.rich_ui
                    .and_then(|stamp| serde_json::to_value(stamp).ok())
            }),
            reply_method: facts.reply_method.or_else(|| {
                row.reply_method
                    .and_then(|method| serde_json::to_value(method).ok())
            }),
            tool_times,
            part_digests: facts.part_digests,
            part_keys: facts.part_keys,
            host_parts: facts.host_parts,
            model_fallback: facts.model_fallback,
            // The contract's projection already shows each reasoning summary as
            // a reasoning part of the display row.
            reasoning_summaries: Vec::new(),
            runner_entry: facts.runner_entry.or(row.runner_entry),
            part_orders: facts.part_orders,
            file_names: None,
            origin: relayed.as_ref().map(|fact| fact.module.clone()),
            host_frames: Vec::new(),
            live_id: facts.live_id,
            reply_model: facts.reply_model,
            joined_sends: None,
            joined,
        };
        // One stored part can show as several display parts: OpenCode 2's
        // tool part holds its call and its result under one key, and a split
        // mid-turn wrapper keeps its stored key before `#host_frame:`. So the
        // stored parts are the row's distinct stored keys.
        let stored: std::collections::HashSet<&str> = row
            .parts
            .iter()
            .map(|part| {
                let key = part.part();
                key.split_once("#host_frame:")
                    .map_or(key, |(stored, _)| stored)
            })
            .collect();
        entry.keep_valid_orders(0..stored.len());
        let header_part = relayed.as_ref().map(|fact| fact.part.to_string());
        let mut parts = Vec::new();
        for (position, part) in row.parts.into_iter().enumerate() {
            match &part {
                DisplayPart::ToolResult(result) => {
                    for failed in &result.unprojected {
                        not_shown.note(raw, &failed.kind, &failed.reason);
                    }
                }
                DisplayPart::Other(other) => {
                    if let Some(reason) = &other.reason {
                        not_shown.note(raw, &other.kind, reason);
                    }
                }
                _ => {}
            }
            // A split wrapper's two edges are host text parts of the framed
            // part, keyed `<stored key>#host_frame:head` and `…:tail`.
            let edge = match &part {
                DisplayPart::Text(text) if text.host && !framed.is_empty() => {
                    Some(text.host_code.clone())
                }
                _ => None,
            };
            let Some((key, part, call_id)) = display_part(part) else {
                continue;
            };
            // A part that held only the header is left empty by the cut.
            if Some(&key) == header_part.as_ref()
                && matches!(&part, Part::Text(text) if text.is_empty())
            {
                continue;
            }
            let slot = key
                .split_once("#host_frame:")
                .map_or(key.as_str(), |(stored, _)| stored);
            let stored = slot.parse::<usize>().unwrap_or(position);
            // The wrapper's edges and the words between them are what the
            // frame says they are; a `host_parts` fact never applies to them.
            if framed.iter().any(|frame| frame.part == slot) {
                let part = match (part, edge) {
                    (Part::Text(text) | Part::Injected(text), Some(code)) => {
                        Part::Host { text, code }
                    }
                    (part, _) => part,
                };
                parts.push(Decoded {
                    stored,
                    key,
                    call_id,
                    part,
                    folded: false,
                });
                continue;
            }
            if matches!(part, Part::Reasoning(_)) && pruned(&entry, stored, pruned_reasoning) {
                continue;
            }
            let part = match part {
                // Its role already makes it host text. A `host_parts` fact
                // naming the part only gives the code for its wording.
                Part::Text(text) | Part::Injected(text) if synthetic => Part::Host {
                    text,
                    code: entry
                        .host_parts
                        .iter()
                        .find(|fact| fact.part == key)
                        .and_then(|fact| fact.host_code.clone()),
                },
                part => match entry.host_part(part, &[key.as_str()]) {
                    Some(part) => part,
                    None => continue,
                },
            };
            parts.push(Decoded {
                stored,
                key,
                call_id,
                part,
                folded: false,
            });
        }
        fold_inline_results(&mut parts);
        add_reasoning_beside(raw, &mut entry, &mut parts);
        entry.disown(&parts);
        parsed.push(Some(Parsed {
            entry: Entry {
                host_frames: framed,
                ..entry
            },
            parts,
            written_when_finished: profile.written_when_finished(),
        }));
    }
    why.log(profile.name());
    not_shown.log(profile.name());
    Ok(assemble(parsed, failures, full))
}

/// Put a reply's `display_reasoning` (llm-runner §4.2) among its parts: thinking
/// the harness stores outside the message, as Antigravity does, or that a switch
/// from another harness couldn't store. Each block goes before the first part
/// shown of the stored block it stood in front of, or of a later one, as the
/// contract's own projection places it. A fact that breaks the contract reads as
/// absent.
///
/// `part_orders` lists stored blocks only, so these get the orders it leaves
/// out where they stand (see [`Entry::order_reasoning_beside`]).
fn add_reasoning_beside(raw: &Value, entry: &mut Entry, parts: &mut Vec<Decoded>) {
    if raw.get("display_reasoning").is_none() || entry.message.role != "assistant" {
        return;
    }
    let blocks = match serde_json::from_value::<ReadMessage>(raw.clone()) {
        Ok(read) if read.check_display_reasoning().is_ok() => read.display_reasoning,
        _ => {
            tracing::debug!(mid = %entry.mid, "ignoring display reasoning that breaks the contract");
            return;
        }
    };
    if blocks.is_empty() {
        return;
    }
    entry.order_reasoning_beside(&blocks);
    let mut shown = 0;
    for block in blocks {
        let before = block.before as usize;
        while parts.get(shown).is_some_and(|part| part.stored < before) {
            shown += 1;
        }
        parts.insert(
            shown,
            Decoded {
                stored: before,
                key: block.part,
                call_id: None,
                part: Part::ReasoningBeside(block.text),
                folded: false,
            },
        );
        shown += 1;
    }
}

/// The positions of the stored blocks `part_orders` lists: all of them, but in
/// a `closed` row not a result beside its call, which shares the call's order.
fn ordered_blocks(content: &[Value], closed: bool) -> Vec<usize> {
    let mut calls = std::collections::HashSet::new();
    let mut ordered = Vec::with_capacity(content.len());
    for (at, block) in content.iter().enumerate() {
        let id = tool_call_id(block);
        let inline = closed
            && block["type"] == "tool_result"
            && id.as_ref().is_some_and(|id| calls.contains(id));
        if block["type"] == "tool_call" {
            calls.extend(id);
        }
        if !inline {
            ordered.push(at);
        }
    }
    ordered
}

/// Fold each tool result into its call when one message stores both, as
/// OpenCode 2's do: the call's part shows the answer, so the result has no part
/// of its own.
fn fold_inline_results(parts: &mut [Decoded]) {
    let calls: Vec<String> = parts
        .iter()
        .filter(|decoded| matches!(decoded.part, Part::Call { .. }))
        .filter_map(|decoded| decoded.call_id.clone())
        .collect();
    for decoded in parts {
        decoded.folded = matches!(decoded.part, Part::Result { .. })
            && decoded
                .call_id
                .as_ref()
                .is_some_and(|id| calls.contains(id));
    }
}

/// The wrapper `frames` names around the text block at `stored`, with the
/// block's text as the wrapper's head, the person's words and its tail. `None`
/// when no frame names the block or its text doesn't carry the wrapper exactly.
fn split_frame<'a>(
    frames: &'a [HostFrame],
    stored: usize,
    block: &'a Value,
) -> Option<(&'a HostFrame, [&'a str; 3])> {
    let frame = frames.iter().find(|frame| frame.part as usize == stored)?;
    if block["type"] != "text" {
        return None;
    }
    let text = block["text"].as_str()?;
    if !attribution::verify_host_frame(frame, text) {
        return None;
    }
    let (head, rest) = text.split_at_checked(frame.head_bytes as usize)?;
    let words = rest.len().checked_sub(frame.tail_bytes as usize)?;
    let (words, tail) = rest.split_at_checked(words)?;
    Some((frame, [head, words, tail]))
}

/// A display part as the app part it becomes, with its key and, for tool calls
/// and results, its call id. A part kind this reader doesn't know is shown the
/// way an unknown Broca block is: as its kind, in text. A part the contract
/// couldn't show (an `other` part with a reason) is unreadable; a tool result
/// keeps its text when one of its files couldn't be shown.
fn display_part(part: DisplayPart) -> Option<(String, Part, Option<String>)> {
    let call = |id: String| Some(id).filter(|id| !id.is_empty());
    Some(match part {
        DisplayPart::Text(text) => (text.part, text_part(text.text), None),
        DisplayPart::Reasoning(text) => (text.part, Part::Reasoning(text.text), None),
        DisplayPart::ToolCall(tool) => {
            // Arguments are served as JSON text; text that isn't JSON stays text.
            let input = serde_json::from_str(&tool.arguments)
                .unwrap_or_else(|_| Value::String(tool.arguments.clone()));
            let name = tool.name;
            let provider_executed = tool.provider_executed;
            (
                tool.part,
                Part::Call {
                    name,
                    input,
                    provider_executed,
                },
                call(tool.tool_call_id),
            )
        }
        DisplayPart::ToolResult(result) => (
            result.part,
            Part::Result {
                media: result.files.iter().filter_map(result_media).collect(),
                content: Value::String(result.content),
                is_error: result.is_error,
            },
            call(result.tool_call_id),
        ),
        DisplayPart::File(file) => {
            // A file the runner stores as bytes names its type, size, pixel size
            // and digest only in its media reference, so the app's descriptor
            // takes them from there; the part names the file. The digest is what
            // the app asks for the image's bytes by (`session.media`).
            let media = file
                .media
                .as_ref()
                .and_then(|media| serde_json::to_value(media).ok())
                .filter(|media| media["type"] == "media_ref")
                .unwrap_or(Value::Null);
            let mime = file.mime.map_or_else(|| media["mime"].clone(), Value::from);
            let raw = json!({"mime": mime, "filename": file.filename,
                "byteCount": media["byte_size"], "width": media["width"], "height": media["height"],
                "sha256": media["sha256"]});
            (file.part, Part::File { raw }, None)
        }
        DisplayPart::Other(other) if other.reason.is_some() => (other.part, Part::Unreadable, None),
        DisplayPart::Other(other) => (other.part, Part::Unknown(json!({"type": other.kind})), None),
        _ => return None,
    })
}

/// The tool times a display row's calls carry, in the shape a read's display
/// facts serve them, or `None` when no call has any.
fn projected_tool_times(row: &DisplayRow) -> Option<Value> {
    let items: Vec<Value> = row
        .parts
        .iter()
        .filter_map(|part| match part {
            DisplayPart::ToolCall(call) => Some(json!({
                "tool_call_id": call.tool_call_id, "started_at": call.started_at,
                "finished_at": call.finished_at, "outcome": call.outcome,
                "output_bytes": call.output_bytes, "unanswered": call.unanswered,
                "call_key": call.call_key, "call_carrier": call.call_carrier,
                "schema_pin": call.schema_pin,
            })),
            _ => None,
        })
        .collect();
    (!items.is_empty()).then_some(Value::Array(items))
}

/// Whether the page names the entry's reasoning block at `stored` as pruned, by
/// the key the runner serves for it.
/// A Broca entry's relay header, when its `attribution` fact checks out against
/// the stored block it names: the block is text and starts with the contract's
/// exact header for that module. A fact that doesn't decode or doesn't match
/// is ignored, and the text is shown whole.
fn relay_header(raw: &Value, content: &[Value]) -> Option<Attribution> {
    let fact = serde_json::from_value::<Attribution>(raw.get("attribution")?.clone()).ok()?;
    let block = content.get(fact.part as usize)?;
    let text = match block {
        Value::String(text) => text.as_str(),
        Value::Object(map) => {
            let kind = map.get("type").or_else(|| map.get("kind"));
            if kind.is_some_and(|kind| kind != "text") {
                return None;
            }
            map.get("text")?.as_str()?
        }
        _ => return None,
    };
    attribution::verify(&fact, text).then_some(fact)
}

/// The text block with its first `bytes` bytes (a verified relay header) cut,
/// or `None` when nothing follows the header.
fn without_header(block: Value, bytes: usize) -> Option<Value> {
    let rest = |text: &str| Some(text.get(bytes..)?.to_owned()).filter(|rest| !rest.is_empty());
    match block {
        Value::String(text) => rest(&text).map(Value::String),
        Value::Object(mut map) => {
            let text = rest(map.get("text")?.as_str()?)?;
            map.insert("text".into(), Value::String(text));
            Some(Value::Object(map))
        }
        _ => None,
    }
}

fn pruned(entry: &Entry, stored: usize, pruned_reasoning: &[PrunedReasoning]) -> bool {
    entry.part_key(stored).is_some_and(|key| {
        pruned_reasoning.iter().any(|pruned| {
            pruned.kind == kinds::REASONING && pruned.mid == entry.mid && pruned.part == key
        })
    })
}

/// An entry's `mid` and `ordinal`. A row can't be shown without its identity,
/// so a missing `mid` or an ordinal that isn't a u64 fails the read.
fn identity(raw: &Value, runner: &str) -> Result<(String, Option<u64>), ReadError> {
    let mid = raw["mid"]
        .as_str()
        .filter(|mid| !mid.is_empty())
        .ok_or_else(|| {
            ReadError::new(
                "identity_unsupported",
                format!("{runner} transcript entry has no mid"),
            )
        })?;
    let ordinal = match raw.get("ordinal") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_u64().ok_or_else(|| {
            ReadError::new(
                "identity_unsupported",
                format!("{runner} entry {mid} has invalid ordinal {value}; expected u64"),
            )
        })?),
    };
    Ok((mid.to_owned(), ordinal))
}

/// Why a read's entries became unreadable placeholders, logged once per read
/// so a broken entry is diagnosed from the log rather than from the runner's
/// store. Quoted values are cut from the reasons: a decode error can quote the
/// stored text.
#[derive(Default)]
struct Unreadable {
    count: usize,
    first: Option<(String, Option<u64>, String)>,
}

impl Unreadable {
    fn note(&mut self, raw: &Value, reason: impl FnOnce() -> String) {
        self.count += 1;
        if self.first.is_none() {
            let mid = raw["mid"].as_str().unwrap_or_default().to_owned();
            self.first = Some((mid, raw["ordinal"].as_u64(), without_quoted(&reason())));
        }
    }

    fn log(self, harness: &str) {
        if let Some((mid, ordinal, reason)) = self.first {
            tracing::warn!(
                harness,
                count = self.count,
                mid,
                ?ordinal,
                reason,
                "stored entries can't be read and show as unreadable; the first is named"
            );
        }
    }
}

/// Parts of a read's entries the runner contract couldn't show, logged once
/// per read. The contract's reasons are its own fixed text, never taken from
/// the stored body, so they are logged as they are.
#[derive(Default)]
struct NotShown {
    count: usize,
    first: Option<(String, Option<u64>, String, String)>,
}

impl NotShown {
    fn note(&mut self, raw: &Value, kind: &str, reason: &str) {
        self.count += 1;
        if self.first.is_none() {
            let mid = raw["mid"].as_str().unwrap_or_default().to_owned();
            self.first = Some((
                mid,
                raw["ordinal"].as_u64(),
                kind.to_owned(),
                reason.to_owned(),
            ));
        }
    }

    fn log(self, harness: &str) {
        if let Some((mid, ordinal, kind, reason)) = self.first {
            tracing::warn!(
                harness,
                count = self.count,
                mid,
                ?ordinal,
                kind,
                reason,
                "parts of stored entries can't be shown; the first is named"
            );
        }
    }
}

/// `text` with every double-quoted stretch replaced by `"…"`.
fn without_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quoted = false;
    for character in text.chars() {
        match (character, quoted) {
            ('"', false) => {
                out.push_str("\"…");
                quoted = true;
            }
            ('"', true) => {
                out.push('"');
                quoted = false;
            }
            (_, false) => out.push(character),
            (_, true) => {}
        }
    }
    out
}

/// The placeholder row for an entry whose payload can't be read. A broken
/// payload must remain visible, but an identity cannot be invented: its
/// placeholder part stands for no stored block, so it carries no `partKey` or
/// `partIndex`.
fn unreadable(raw: &Value, runner: &str) -> Result<Row, ReadError> {
    let (mid, ordinal) = identity(raw, runner)?;
    Ok(Row {
        mid,
        ordinal,
        written_at: timestamp(raw),
        display: json!({"role":"unknown", "text":"[Unreadable transcript entry]", "unreadable":true,
            "blockSummaries":[], "parts":[{"type":"text", "text":"[Unreadable transcript entry]"}]}),
        results: Vec::new(),
        run: None,
    })
}

/// Build the rows of a decoded range in order, pairing each tool result with its
/// call first, so a result in a later message still decorates the call.
fn assemble(
    parsed: Vec<Option<Parsed>>,
    mut failures: HashMap<usize, Row>,
    full: bool,
) -> Vec<Row> {
    let outcomes = tool_outcomes(&parsed, full);
    parsed
        .into_iter()
        .enumerate()
        .map(|(index, message)| match message {
            Some(message) => project(message, index, &outcomes, full),
            None => failures.remove(&index).expect("unreadable row retained"),
        })
        .collect()
}

/// Remove the part identity members (`partKey`, `partIndex`, `callId`) from every
/// row under `value`, giving the bytes a reader served before it carried them.
/// File parts keep `partIndex`, which they carried before the other parts did.
/// Tests use this to hold new replies to sample sets recorded without the members.
pub fn without_part_identity(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(Value::Array(parts)) = object.get_mut("parts") {
                for part in parts.iter_mut().filter_map(Value::as_object_mut) {
                    part.remove(PART_KEY);
                    part.remove(CALL_ID);
                    if part.get("type").and_then(Value::as_str) != Some("file") {
                        part.remove(PART_INDEX);
                    }
                }
            }
            if let Some(Value::Array(calls)) = object.get_mut("toolCalls") {
                for call in calls.iter_mut().filter_map(Value::as_object_mut) {
                    call.remove(CALL_ID);
                }
            }
            // Rows sit under `messages`, `newTurns` or a `resync` page. A part's own
            // members (a tool's arguments, say) are message content, not rows.
            for (key, child) in object.iter_mut() {
                if key != "parts" && key != "toolCalls" {
                    without_part_identity(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(without_part_identity),
        _ => {}
    }
}

fn tool_call_id(value: &Value) -> Option<String> {
    value
        .get("tool_call_id")
        .or_else(|| value.get("toolCallId"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// A text block, or an injected one when it is a system reminder.
fn text_part(text: String) -> Part {
    if text.trim_start().starts_with("<system-reminder>") {
        Part::Injected(text)
    } else {
        Part::Text(text)
    }
}

fn decode_part(value: Value) -> Option<Part> {
    match value {
        Value::String(text) => Some(text_part(text)),
        Value::Object(map) => {
            let kind = map
                .get("type")
                .or_else(|| map.get("kind"))
                .and_then(Value::as_str);
            let part = match kind {
                Some("text") | None => map
                    .get("text")
                    .and_then(Value::as_str)
                    .map(|text| text_part(text.into()))
                    .unwrap_or_else(|| Part::Unknown(Value::Object(map.clone()))),
                Some("reasoning") => map
                    .get("text")
                    .and_then(Value::as_str)
                    .map(|text| Part::Reasoning(text.into()))
                    .unwrap_or_else(|| Part::Unknown(Value::Object(map.clone()))),
                // Encrypted reasoning is private metadata, never a text fallback.
                Some("redacted_reasoning") => return None,
                Some("injected" | "system-reminder") => Part::Injected(
                    map.get("text")
                        .or_else(|| map.get("content"))
                        .map(body)
                        .unwrap_or_else(|| body(&Value::Object(map.clone()))),
                ),
                Some("file" | "artifact") => Part::File {
                    raw: Value::Object(map),
                },
                // A file the runner keeps as bytes, as Broca stores a photo an app
                // sent into the prompt, or a reference to one (`media_ref`), as a
                // read asking for `media_refs` serves it: its type, size, pixel
                // size and digest, which the app asks for its bytes by
                // (`session.media`).
                Some("media" | "media_ref") => Part::File {
                    raw: json!({"mime": map.get("mime"), "sha256": map.get("sha256"),
                        "byte_count": map.get("byte_size"), "width": map.get("width"),
                        "height": map.get("height")}),
                },
                Some("tool_call") => Part::Call {
                    name: map
                        .get("name")
                        .or_else(|| map.get("tool_name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    input: map.get("input").cloned().unwrap_or(Value::Null),
                    // Broca stores no tool its provider ran: it never asks a
                    // provider for a hosted tool.
                    provider_executed: false,
                },
                Some("tool_result") => {
                    let is_error = map
                        .get("is_error")
                        .or_else(|| map.get("isError"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    match (map.get("content"), map.get("output")) {
                        (None, Some(output)) => stored_output(output, is_error),
                        (content, _) => Part::Result {
                            content: content.cloned().unwrap_or(Value::Null),
                            is_error,
                            media: Vec::new(),
                        },
                    }
                }
                Some("turn_end") => return None,
                // The provider handing a reply from one model to another: bookkeeping
                // Broca echoes back to the provider, with no text for the model or the
                // person. Shown as an unknown part, its JSON (the provider's block
                // included) would sit among the reply's text.
                Some("provider_fallback") => return None,
                // An item in the provider's own format that Broca stores only to
                // send back to the provider, such as a persistent reasoning run's
                // deadline and clock items. It holds nothing for the person, and
                // shown as an unknown part its JSON would sit among the reply.
                Some("provider_item") => return None,
                Some(_) => Part::Unknown(Value::Object(map)),
            };
            Some(part)
        }
        other => Some(Part::Unknown(other)),
    }
}

/// A tool result stored as Broca's `output` envelope, as the model was given
/// it: the runner contract's own conversion (`owned_broca::tool_output`) turns
/// text, JSON, a denial or an error into the text the model read, and lists
/// each picture or document apart. An envelope that conversion refuses is shown
/// as stored rather than dropped, so a call never loses its answer.
fn stored_output(output: &Value, is_error: bool) -> Part {
    match cortexkit_role_llm_runner::serializer_profile::owned_broca::tool_output(output, is_error)
    {
        Ok(view) => Part::Result {
            content: Value::String(view.text),
            is_error: view.is_error,
            media: view.media.iter().map(media_descriptor).collect(),
        },
        Err(_) => Part::Result {
            content: output.clone(),
            is_error,
            media: Vec::new(),
        },
    }
}

/// The apps' file descriptor for a picture or document in a tool's answer: the
/// same members a stored photo's file part has, without a part index, since it
/// sits inside the call rather than in the message.
fn media_descriptor(
    media: &cortexkit_role_llm_runner::serializer_profile::owned_broca::MediaRef,
) -> Value {
    let mut descriptor = json!({"type": "file", "mime": media.mime, "sha256": media.sha256,
        "byteCount": media.byte_size});
    if let (Some(width), Some(height)) = (media.width, media.height) {
        descriptor["width"] = json!(width);
        descriptor["height"] = json!(height);
    }
    descriptor
}

/// The apps' descriptor for a picture or document in a tool's answer, from a
/// runner's display projection: the same members [`media_descriptor`] gives one
/// from Broca's envelope, taken from the file's media reference, which describes
/// the bytes the apps ask for by digest (`session.media`). A file the result
/// names only by URL has no such bytes, so it isn't listed.
fn result_media(file: &cortexkit_role_llm_runner::display::FilePart) -> Option<Value> {
    let media = serde_json::to_value(file.media.as_ref()?).ok()?;
    if media["type"] != "media_ref" || !media["sha256"].is_string() {
        return None;
    }
    let mime = match &media["mime"] {
        Value::String(mime) => Value::String(mime.clone()),
        _ => json!(file.mime),
    };
    let mut descriptor = json!({"type": "file", "mime": mime, "sha256": media["sha256"],
        "byteCount": media["byte_size"]});
    if let (Some(width), Some(height)) = (media["width"].as_u64(), media["height"].as_u64()) {
        descriptor["width"] = json!(width);
        descriptor["height"] = json!(height);
    }
    Some(descriptor)
}

struct Outcome {
    content: Value,
    is_error: bool,
    media: Vec<Value>,
    /// The stored message that holds this result.
    mid: String,
}

fn tool_outcomes(messages: &[Option<Parsed>], full: bool) -> HashMap<(usize, usize), Outcome> {
    let mut unanswered: VecDeque<(usize, usize, Option<&str>)> = VecDeque::new();
    let mut outcomes = HashMap::new();
    for (index, message) in messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| m.as_ref().map(|m| (i, m)))
    {
        for (part_index, decoded) in message.parts.iter().enumerate() {
            let id = decoded.call_id.as_deref();
            match &decoded.part {
                Part::Call { .. } => unanswered.push_back((index, part_index, id)),
                Part::Result {
                    content,
                    is_error,
                    media,
                } => {
                    let slot = match id {
                        Some(id) => unanswered
                            .iter()
                            .position(|(_, _, call)| *call == Some(id))
                            .or_else(|| {
                                (!full)
                                    .then(|| {
                                        unanswered.iter().position(|(_, _, call)| call.is_none())
                                    })
                                    .flatten()
                            }),
                        None => (!unanswered.is_empty()).then_some(0),
                    };
                    if let Some(slot) = slot {
                        let (call_message, call_part, _) =
                            unanswered.remove(slot).expect("pending call");
                        outcomes.insert(
                            (call_message, call_part),
                            Outcome {
                                content: content.clone(),
                                is_error: *is_error,
                                media: media.clone(),
                                mid: message.entry.mid.clone(),
                            },
                        );
                    }
                }
                _ => {}
            }
        }
    }
    outcomes
}

fn project(
    mut message: Parsed,
    index: usize,
    outcomes: &HashMap<(usize, usize), Outcome>,
    full: bool,
) -> Row {
    let text = message
        .parts
        .iter()
        .filter_map(|decoded| match &decoded.part {
            Part::Text(text) | Part::Injected(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    let mut parts = Vec::new();
    let mut calls = Vec::new();
    let mut summaries = Vec::new();
    let mut incomplete = Vec::new();
    let mut results = Vec::new();
    for (part_index, decoded) in message.parts.iter().enumerate() {
        let stored = decoded.stored;
        let mut value = match &decoded.part {
            Part::Text(text) => json!({"type":"text", "text":text}),
            Part::Reasoning(text) | Part::ReasoningBeside(text) => {
                json!({"type":"reasoning", "text":text})
            }
            Part::Injected(text) => json!({"type":"injected", "text":text}),
            Part::Host { text, code } => {
                let mut value = json!({"type":"injected", "text":text, "host":true});
                if let Some(code) = code {
                    value["hostCode"] = json!(code);
                }
                value
            }
            Part::Call {
                name,
                input,
                provider_executed,
            } => {
                let times = crate::tool_times::items(message.entry.tool_times.as_ref());
                // The runner's name for the call wins over the stored body's,
                // so the row names the tool as its live frames did.
                let name = decoded
                    .call_id
                    .as_deref()
                    .zip(times)
                    .and_then(|(id, items)| crate::tool_times::name(items, id))
                    .unwrap_or(if name.is_empty() && !full {
                        "unknown"
                    } else {
                        name
                    });
                let serialized = if input.is_null() {
                    "{}".into()
                } else {
                    body(input)
                };
                let arguments = if full {
                    serialized.as_str()
                } else {
                    truncate(&serialized, ARGUMENT_BYTES)
                };
                let truncated = arguments.len() < serialized.len();
                let mut value = json!({"type":"tool", "tool":name, "arguments":arguments, "argumentsTruncated":truncated});
                // Broca's shape has no place for the fact, so a closed row
                // carries it beside the call's times.
                let provider_executed = *provider_executed
                    || decoded
                        .call_id
                        .as_deref()
                        .zip(times)
                        .is_some_and(|(id, items)| crate::tool_times::provider_executed(items, id));
                if provider_executed {
                    value["providerExecuted"] = json!(true);
                }
                if full {
                    value["arguments"] = input.clone();
                }
                let mut call =
                    json!({"name":name, "arguments":arguments, "argumentsTruncated":truncated});
                if let Some(outcome) = outcomes.get(&(index, part_index)) {
                    let id = decoded.call_id.clone();
                    let id = id.filter(|_| outcome.mid != message.entry.mid);
                    results.extend(id.map(|id| (id, outcome.mid.clone())));
                    value["outputBytes"] = json!(body(&outcome.content).len());
                    call["outputBytes"] = value["outputBytes"].clone();
                    if outcome.is_error {
                        value["isError"] = json!(true);
                    }
                    if full {
                        value["content"] = json!(result_text(&outcome.content));
                        value["isError"] = json!(outcome.is_error);
                        if !outcome.media.is_empty() {
                            value["media"] = json!(outcome.media);
                        }
                    }
                } else if full {
                    incomplete.push(name.to_string());
                }
                if let Some(id) = &decoded.call_id {
                    call[CALL_ID] = json!(id);
                    if let Some(items) = times {
                        crate::tool_times::apply(&mut value, items, id);
                        // The stored result says how the call ended once
                        // there is one; until then the runner's facts do.
                        if !outcomes.contains_key(&(index, part_index)) {
                            crate::tool_times::finish(&mut value, items, id);
                            if let Some(bytes) = value.get("outputBytes") {
                                call["outputBytes"] = bytes.clone();
                            }
                        }
                    }
                }
                crate::tool_input::attach(&mut value, Some(input), full);
                crate::simple::note_ask(&mut value, name, input);
                // Before the page cuts it, while the whole text is at hand.
                crate::say::mark(&mut value, name, input);
                calls.push(call);
                summaries.push(name.to_string());
                value
            }
            Part::Result { .. } if decoded.folded => continue,
            Part::Result {
                content,
                is_error,
                media,
            } if full => {
                let mut value =
                    json!({"type":"tool", "content":result_text(content), "isError":is_error});
                if !media.is_empty() {
                    value["media"] = json!(media);
                }
                value
            }
            Part::Result { .. } => continue,
            Part::File { .. } | Part::Unknown(_) | Part::Unreadable if full => continue,
            Part::File { raw } => file_part(stored, raw),
            Part::Unknown(raw) => json!({"type":"text", "text":body(raw)}),
            Part::Unreadable => json!({"type":"unreadable"}),
        };
        // The stored block's identity, never the part's position in this row.
        value[PART_KEY] = json!(decoded.key);
        if !matches!(decoded.part, Part::ReasoningBeside(_)) {
            value[PART_INDEX] = json!(stored);
        }
        if let Some(id) = &decoded.call_id {
            value[CALL_ID] = json!(id);
        }
        // The order announced for the block live, so an app replaces that
        // live block with this part in place.
        let order = match decoded.part {
            Part::ReasoningBeside(_) => message.entry.order_beside(&decoded.key),
            _ => message.entry.order_of(stored, &decoded.key),
        };
        if let Some(order) = order {
            value[ORDER] = json!(order);
        }
        parts.push(value);
    }
    let files: Vec<Value> = parts
        .iter()
        .filter(|part| part["type"] == "file")
        .map(|part| {
            let mut descriptor = part.clone();
            let descriptor_fields = descriptor.as_object_mut().expect("file object");
            descriptor_fields.remove("type");
            // `files` already named each file's `partIndex`; it stays as it was.
            descriptor_fields.remove(PART_KEY);
            descriptor
        })
        .collect();
    let mut display = json!({"role":message.entry.message.role, "text":text, "blockSummaries":summaries, "parts":parts});
    if !calls.is_empty() {
        display["toolCalls"] = json!(calls);
    }
    if !files.is_empty() {
        display["files"] = json!(files);
    }
    if !incomplete.is_empty() {
        display["fullContentUnavailable"] = json!(format!(
            "matching tool result not retained or not yet recorded for {}",
            incomplete.join(", ")
        ));
    }
    let completed = message
        .entry
        .completed_at_ms
        .or(message.entry.message.completed_at_ms);
    if let Some(at) = completed {
        display["completedAtMs"] = json!(at);
    } else if message.entry.message.role == "assistant" {
        // A runner that writes an assistant message only once it has finished
        // dates its end by the write; for any other, the end is unknown.
        match message
            .entry
            .written_at
            .filter(|_| message.written_when_finished)
        {
            Some(at) => display["completedAtMs"] = json!(at),
            None => display["completion"] = json!("unknown"),
        }
    }
    // A message another module relayed, drawn as from that module.
    if let Some(module) = &message.entry.origin {
        display["origin"] = json!({"module": module});
    }
    // Each message the person sent that a host wrapped, in stored order: the
    // part holding its words, and the wrapper's code. A host can wrap several
    // in one stored message, and the apps draw each as its own message, from
    // the part this names, never by reading the keys of the parts around it.
    if let Some(joined) = &message.entry.joined_sends {
        // A row in Broca's shape: the ranges count in its own text blocks.
        let content = &message.entry.message.content;
        let words = joined.iter().map(|sent| {
            let text = content.get(sent.part as usize)?["text"].as_str()?;
            text.get(sent.start as usize..sent.end as usize)
        });
        if let Some(words) = words.collect::<Option<Vec<&str>>>() {
            message.entry.joined = joined_rows(joined, &words);
        }
    }
    if !message.entry.joined.is_empty() {
        display[JOINED] = Value::Array(message.entry.joined);
    }
    if let Some(model) = message.entry.reply_model {
        display[REPLY_MODEL] = json!(model);
    }
    if let Some(live) = message.entry.live_id {
        display[LIVE_ID] = json!(live);
    }
    if !message.entry.host_frames.is_empty() {
        display["hostFrames"] = message
            .entry
            .host_frames
            .iter()
            .map(|frame| json!({"partKey": frame.part, "code": frame.code}))
            .collect();
    }
    // A reply another model wrote in place of the one asked for, which the
    // apps note quietly under the reply, naming both. Only a reply may carry
    // one; the contract refuses it on every other role.
    if let Some(fallback) = message
        .entry
        .model_fallback
        .as_ref()
        .filter(|fallback| fallback.check(&message.entry.message.role).is_ok())
    {
        let mut note = json!({"requested": fallback.requested, "answered": fallback.answered});
        // Why the model asked for didn't answer, when the runner recorded it.
        for (member, value) in [
            ("by", &fallback.by),
            ("category", &fallback.category),
            ("cause", &fallback.cause),
        ] {
            if let Some(value) = value {
                note[member] = json!(value);
            }
        }
        display["modelFallback"] = note;
    }
    // An entry the runner wrote itself, such as the empty reply it records
    // when the host saved none for a finished step. The apps never draw it as
    // the model's failure to answer.
    if let Some(entry) = &message.entry.runner_entry {
        display["runnerEntry"] = json!({"code": entry.code});
    }
    if let Some(id) = message
        .entry
        .client_message_id
        .or(message.entry.message.client_message_id)
    {
        display["clientMessageId"] = json!(id);
    }
    // Only assistant rows carry the stamp (llm-runner §9.17); the phone draws rich UI
    // only for a stamped row and plain Markdown otherwise.
    if message.entry.message.role == "assistant" {
        if let Some(stamp) = message.entry.rich_ui.as_ref().and_then(rich_ui) {
            display["richUi"] = stamp;
        }
        // The reply method recorded as the reply was written, which the apps
        // read the row by instead of today's plan. Absent means unknown.
        if let Some(method) = message.entry.reply_method.as_ref().and_then(reply_method) {
            display[REPLY_METHOD] = json!(method);
        }
    }
    // A message's start is the creation time the host recorded, which runners
    // serve as `created_at` with the read's display facts. It is kept as
    // recorded, even when later than the finish. A row without one is dated by
    // when the runner stored it, which for a reply comes after it finished; that
    // date is held to the finish, so no row ends before it starts.
    let started = message
        .entry
        .created_at_ms
        .or(message.entry.message.created_at_ms)
        .or_else(|| {
            let stored = message.entry.written_at?;
            Some(completed.map_or(stored, |done| stored.min(done)))
        });
    Row {
        mid: message.entry.mid,
        ordinal: message.entry.ordinal,
        written_at: started,
        display,
        results,
        run: None,
    }
}

/// A runner's rich UI stamp as the phone reads it, or `None` when the stamp is
/// malformed (the contract's own validation), so the row is drawn without one.
pub fn rich_ui(raw: &Value) -> Option<Value> {
    let stamp =
        serde_json::from_value::<cortexkit_role_llm_runner::rich_ui::RichUiStamp>(raw.clone())
            .ok()?;
    Some(json!({
        "dialect": stamp.dialect(),
        "catalogDigest": stamp.catalog_digest(),
    }))
}

fn file_part(index: usize, raw: &Value) -> Value {
    let pointer = raw
        .get("artifact")
        .filter(|value| value.is_object())
        .unwrap_or(raw);
    let mut descriptor = json!({"type":"file", "partIndex":index});
    for (field, snake) in [
        ("mime", "mime"),
        ("filename", "filename"),
        ("attachmentId", "attachment_id"),
        ("artifactId", "artifact_id"),
        ("title", "title"),
        ("sha256", "sha256"),
    ] {
        if let Some(value) = pointer
            .get(field)
            .or_else(|| pointer.get(snake))
            .or_else(|| raw.get(field))
            .or_else(|| raw.get(snake))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            descriptor[field] = json!(value);
        }
    }
    for (field, snake) in [
        ("byteCount", "byte_count"),
        ("width", "width"),
        ("height", "height"),
    ] {
        if let Some(value) = pointer
            .get(field)
            .or_else(|| pointer.get(snake))
            .or_else(|| raw.get(field))
            .or_else(|| raw.get(snake))
            .and_then(Value::as_u64)
        {
            descriptor[field] = json!(value);
        }
    }
    if let Some(value) = pointer
        .get("sealed")
        .or_else(|| raw.get("sealed"))
        .and_then(Value::as_bool)
    {
        descriptor["sealed"] = json!(value);
    }
    descriptor
}

fn timestamp(raw: &Value) -> Option<i64> {
    [
        "created_at_ms",
        "createdAtMs",
        "created_at",
        "createdAt",
        "timestampMs",
        "timestamp_ms",
        "written_at",
    ]
    .into_iter()
    .find_map(|key| raw.get(key).and_then(Value::as_i64))
}

fn body(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        _ => value.to_string(),
    }
}

fn result_text(value: &Value) -> String {
    match value {
        Value::Array(blocks) => blocks
            .iter()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .collect(),
        other => body(other),
    }
}

fn truncate(value: &str, cap: usize) -> &str {
    let mut end = value.len().min(cap);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A message from before a chat switched harness is served in Broca's
    /// shape. Its row is the one its own harness's shape gives, for what only
    /// other harnesses store: a result inside its call's message, a call id
    /// used twice in one message, a `user` message that is only a tool's
    /// answer, one with words beside the answer, and a message the host
    /// wrapped.
    #[test]
    fn a_message_in_brocas_shape_reads_as_in_its_own_harnesss_shape() {
        let frame = {
            let head = attribution::host_frames::CLAUDE_CODE_MID_TURN_HEAD;
            let tail = attribution::host_frames::CLAUDE_CODE_MID_TURN_TAIL;
            (
                format!("{head}please hurry{tail}"),
                json!([{"part": 0, "code": "claude_code_mid_turn",
                    "head_bytes": head.len(), "tail_bytes": tail.len()}]),
            )
        };
        let entry = |ordinal: u64, facts: Value, message: Value| {
            let mut entry = json!({"mid": format!("m{ordinal}"), "ordinal": ordinal,
                "written_at": 1_000 + ordinal, "created_at": 1_000 + ordinal,
                "completed_at": 2_000 + ordinal, "message": message});
            entry
                .as_object_mut()
                .unwrap()
                .extend(facts.as_object().unwrap().clone());
            entry
        };
        let call = |id: &str, input: &str| {
            json!({"type": "tool_call", "tool_call_id": id, "tool_name": "read",
                "input": {"path": input}})
        };
        let answer = |id: &str, text: &str| {
            json!({"type": "tool_result", "tool_call_id": id,
                "output": {"kind": "text", "text": text}})
        };
        let claude = (
            DisplayProfile::ClaudeCode,
            vec![
                entry(
                    1,
                    json!({}),
                    json!({"role": "assistant", "content": [
                        {"type": "text", "text": "Reading both."},
                        {"type": "tool_use", "id": "c1", "name": "read", "input": {"path": "a"}},
                        {"type": "tool_use", "id": "c2", "name": "read", "input": {"path": "b"}}]}),
                ),
                entry(
                    2,
                    json!({}),
                    json!({"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": "c1", "content": "first"}]}),
                ),
                entry(
                    3,
                    json!({}),
                    json!({"role": "user", "content": [
                        {"type": "tool_result", "tool_use_id": "c2", "content": "second"},
                        {"type": "text", "text": "and one more thing"}]}),
                ),
                entry(
                    4,
                    json!({"host_frames": frame.1}),
                    json!({"role": "system", "content": [{"type": "text", "text": frame.0}]}),
                ),
            ],
            vec![
                entry(
                    1,
                    json!({}),
                    json!({"role": "assistant", "content": [
                        {"type": "text", "text": "Reading both."},
                        call("c1", "a"), call("c2", "b")]}),
                ),
                entry(
                    2,
                    json!({}),
                    json!({"role": "user", "content": [answer("c1", "first")]}),
                ),
                entry(
                    3,
                    json!({}),
                    json!({"role": "user", "content": [answer("c2", "second"),
                        {"type": "text", "text": "and one more thing"}]}),
                ),
                entry(
                    4,
                    json!({"host_frames": frame.1}),
                    json!({"role": "system", "content": [{"type": "text", "text": frame.0}]}),
                ),
            ],
        );
        let (profile, native, closed) = claude;
        {
            for full in [false, true] {
                let native = display_rows(&native, full, profile, &[]).unwrap();
                let closed = closed_rows(&closed, full, &[]).unwrap();
                assert_eq!(native.len(), closed.len());
                for (native, closed) in native.iter().zip(&closed) {
                    assert_eq!(
                        (&native.mid, native.ordinal, native.written_at),
                        (&closed.mid, closed.ordinal, closed.written_at)
                    );
                    assert_eq!(native.display, closed.display, "{} full={full}", native.mid);
                }
            }
        }
        // OpenCode 2 stores a call and its result under one key, so the parts
        // after the first call have other keys and positions here.
        let inline = |full| {
            closed_rows(
                &[entry(
                    5,
                    // A result beside its call shares the call's order, so
                    // the list leaves it out.
                    json!({"part_keys": ["0", "1", "2", "3", "4"], "part_orders": [
                        {"part": "0", "order": 0}, {"part": "2", "order": 1},
                        {"part": "4", "order": 3}]}),
                    json!({"role": "assistant", "content": [
                        call("same", "a"), answer("same", "one"),
                        call("same", "b"), answer("same", "three"),
                        {"type": "text", "text": "Done."}]}),
                )],
                full,
                &[],
            )
            .unwrap()
            .remove(0)
            .display
        };
        let shown = |display: &Value| -> Vec<(String, u64, u64)> {
            display["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| {
                    (
                        part["type"].as_str().unwrap().to_owned(),
                        part["partIndex"].as_u64().unwrap(),
                        part["outputBytes"].as_u64().unwrap_or_default(),
                    )
                })
                .collect()
        };
        let expected = vec![
            ("tool".to_owned(), 0, 3),
            ("tool".to_owned(), 2, 5),
            ("text".to_owned(), 4, 0),
        ];
        let page = inline(false);
        assert_eq!(shown(&page), expected);
        let orders: Vec<_> = page["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| part[ORDER].as_u64())
            .collect();
        assert_eq!(orders, [Some(0), Some(1), Some(3)]);
        let full = inline(true);
        assert_eq!(shown(&full), expected);
        assert_eq!(full["parts"][0]["content"], "one");
        assert_eq!(full["parts"][1]["content"], "three");
    }

    /// The facts beside a closed row name its parts `m7#0`, and the row lists no
    /// keys of its own. Each still finds its part: a block's order, text the
    /// host wrote, and reasoning the runner has pruned.
    #[test]
    fn a_closed_rows_facts_find_their_parts() {
        let reply = json!({"mid":"m1", "ordinal":8, "written_at":9,
            "part_orders":[{"part":"m7#0", "order":0}, {"part":"m7#1", "order":3}],
            "message":{"role":"assistant", "content":[
                {"type":"reasoning", "text":"Weigh it."}, {"type":"text", "text":"Done."}]}});
        let row = closed_rows(std::slice::from_ref(&reply), false, &[])
            .unwrap()
            .remove(0);
        assert_eq!(row.display["parts"][0][ORDER], 0);
        assert_eq!(row.display["parts"][1][ORDER], 3);
        let pruned: Vec<PrunedReasoning> = serde_json::from_value(json!([
            {"mid":"m1", "part":"m7#0", "kind":"reasoning",
             "bytes":40, "sha256":"ab"}]))
        .unwrap();
        let row = closed_rows(&[reply], false, &pruned).unwrap().remove(0);
        let parts = row.display["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 1, "{parts:?}");
        assert_eq!(parts[0]["text"], "Done.");

        let asked = json!({"mid":"m2", "ordinal":9, "written_at":9,
            "host_parts":[{"part":"m8#1"}],
            "message":{"role":"user", "content":[{"type":"text", "text":"Hi"},
                {"type":"text", "text":"The host's note"}]}});
        let row = closed_rows(&[asked], false, &[]).unwrap().remove(0);
        assert_eq!(row.display["text"], "Hi");
        assert_eq!(row.display["parts"][1]["host"], true);
    }

    /// A file keeps its name in a closed row, though Broca's shape has none.
    #[test]
    fn a_closed_row_names_its_files() {
        let sent = json!({"mid":"m1", "ordinal":1, "written_at":9,
            "file_names":[{"part":1, "name":"report.pdf"}],
            "message":{"role":"user", "content":[{"type":"text", "text":"Read this."},
                {"type":"media_ref", "mime":"application/pdf", "sha256":"ab", "byte_size":7},
                {"type":"media_ref", "mime":"application/pdf", "sha256":"cd", "byte_size":8}]}});
        let row = closed_rows(&[sent], false, &[]).unwrap().remove(0);
        assert_eq!(row.display["files"][0]["filename"], "report.pdf");
        assert!(row.display["files"][1].get("filename").is_none());
    }

    /// A closed row may come from any harness, so it says itself when it
    /// finished and which of its calls the model's provider ran. A row of
    /// Broca's own finished when it was written.
    #[test]
    fn a_closed_row_never_takes_its_finish_from_the_write() {
        let mut reply = json!({"mid":"m1", "ordinal":1, "written_at":9, "tool_times":[
                {"tool_call_id":"c1", "provider_executed":true}, {"tool_call_id":"c2"}],
            "message":{"role":"assistant", "content":[
                {"type":"tool_call", "tool_call_id":"c1", "tool_name":"web_search", "input":{}},
                {"type":"tool_call", "tool_call_id":"c2", "tool_name":"read", "input":{}}]}});
        let closed = |reply: &Value| {
            closed_rows(std::slice::from_ref(reply), false, &[])
                .unwrap()
                .remove(0)
                .display
        };
        let display = closed(&reply);
        assert_eq!(display["completion"], "unknown");
        assert!(display.get("completedAtMs").is_none());
        assert_eq!(display["parts"][0]["providerExecuted"], true);
        assert!(display["parts"][1].get("providerExecuted").is_none());
        let own = rows(std::slice::from_ref(&reply), false).unwrap().remove(0);
        assert_eq!(own.display["completedAtMs"], 9);
        reply["completed_at"] = json!(7);
        assert_eq!(closed(&reply)["completedAtMs"], 7);
    }

    /// Thinking served beside a reply stands where the reply had it, whichever
    /// shape the reply's row has, and where the contract's own projection puts
    /// it. It names no stored position. Without a hole for it, the reply's orders
    /// go with it.
    #[test]
    fn a_reply_shows_the_reasoning_served_beside_it() {
        let beside = json!([
            {"part": "thought", "before": 0, "text": "First."},
            {"part": "left_out:0", "before": 1, "text": "Then."},
            {"part": "left_out:1", "before": 1, "text": "And then."},
            {"part": "left_out:2", "before": 2, "text": "Last."}]);
        let reply = json!({"mid": "m1", "ordinal": 1, "role": "assistant",
            "display_reasoning": beside, "part_keys": ["0", "1"],
            "part_orders": [{"part": "0", "order": 0}, {"part": "1", "order": 1}],
            "message": {"role": "assistant", "content": [
                {"type": "text", "text": "I read it."},
                {"type": "tool_call", "tool_call_id": "c1", "tool_name": "read", "input": {}}]}});
        let mut step = reply.clone();
        step["message"] = json!({"id": "m1", "kind": "model", "role": "model", "status": 1,
            "createdAt": 1, "finishedAt": 2, "parts": [{"text": "I read it."},
                {"functionCall": {"id": "c1", "name": "read", "args": {}}}]});
        let shown = |row: &Row| -> Vec<Value> {
            row.display["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| {
                    assert!(part.get(ORDER).is_none(), "{part}");
                    json!([
                        part["type"],
                        part["partKey"],
                        part.get(PART_INDEX),
                        part["text"]
                    ])
                })
                .collect()
        };
        let expected = [
            json!(["reasoning", "thought", null, "First."]),
            json!(["text", "0", 0, "I read it."]),
            json!(["reasoning", "left_out:0", null, "Then."]),
            json!(["reasoning", "left_out:1", null, "And then."]),
            json!(["tool", "1", 1, null]),
            json!(["reasoning", "left_out:2", null, "Last."]),
        ];
        for full in [false, true] {
            let own = rows(std::slice::from_ref(&reply), full).unwrap().remove(0);
            assert_eq!(shown(&own), expected, "full={full}");
            assert_eq!(own.display["text"], "I read it.");
            let gemini = display_rows(
                std::slice::from_ref(&step),
                full,
                DisplayProfile::Antigravity,
                &[],
            )
            .unwrap()
            .remove(0);
            assert_eq!(shown(&gemini), expected, "full={full}");
        }
        let blocks: Vec<cortexkit_role_llm_runner::read::DisplayReasoning> =
            serde_json::from_value(beside).unwrap();
        let contract = display::project_with_facts(
            serializer_profile::GEMINI_STEPS,
            &step["message"],
            None,
            &ProjectionFacts::default().with_display_reasoning(&blocks),
        )
        .unwrap();
        let keys: Vec<&str> = contract.parts.iter().map(|part| part.part()).collect();
        let ours: Vec<&str> = expected
            .iter()
            .map(|part| part[1].as_str().unwrap())
            .collect();
        assert_eq!(keys, ours);

        // A fact that breaks the contract, or stands beside a person's message,
        // costs only itself.
        for broken in [
            json!([{"part": "1", "before": 0, "text": "A stored part's key"}]),
            json!([{"part": "a", "before": 3, "text": "Past the end"}]),
            json!([{"part": "a", "before": 0, "text": ""}]),
            json!("not a list"),
        ] {
            let mut reply = reply.clone();
            reply["display_reasoning"] = broken.clone();
            let row = rows(&[reply], false).unwrap().remove(0);
            let parts = row.display["parts"].as_array().unwrap();
            assert_eq!(parts.len(), 2, "{broken}");
            assert_eq!(parts[1][ORDER], 1, "{broken}");
        }
    }

    /// Thinking served beside a reply has the order the runner left out for it,
    /// under which it was announced live.
    #[test]
    fn reasoning_beside_a_reply_fills_the_hole_it_left() {
        let orders = |stored: [u32; 2], before: &[u32]| -> Vec<Option<u64>> {
            let beside: Vec<Value> = before
                .iter()
                .enumerate()
                .map(|(n, at)| json!({"part": format!("t{n}"), "before": at, "text": "Hm."}))
                .collect();
            let reply = json!({"mid": "m1", "ordinal": 1, "display_reasoning": beside,
                "part_orders": [{"part": "0", "order": stored[0]},
                    {"part": "1", "order": stored[1]}],
                "message": {"id": "m1", "kind": "model", "role": "model", "status": 1,
                    "createdAt": 1, "finishedAt": 2, "parts": [{"text": "I read it."},
                        {"functionCall": {"id": "c1", "name": "read", "args": {}}}]}});
            let rows = display_rows(&[reply], false, DisplayProfile::Antigravity, &[]);
            let parts = rows.unwrap().remove(0).display["parts"].clone();
            let parts = parts.as_array().unwrap().iter();
            parts.map(|part| part[ORDER].as_u64()).collect()
        };
        let all = |orders: &[u64]| orders.iter().copied().map(Some).collect::<Vec<_>>();
        assert_eq!(orders([1, 2], &[0]), all(&[0, 1, 2]));
        assert_eq!(orders([2, 4], &[0, 0, 1]), all(&[0, 1, 2, 3, 4]));
        assert_eq!(orders([0, 1], &[2]), all(&[0, 1, 2]));
        // No hole, or one of another size: nobody can say which is whose.
        assert_eq!(orders([0, 1], &[0]), [None; 3]);
        assert_eq!(orders([2, 3], &[0]), [None; 3]);
    }

    /// A reply stored from an ordered message gives each part the order
    /// announced for its block live, found by the runner's part key, with the
    /// hole a dropped block left. Other roles, and a malformed fact, carry none.
    #[test]
    fn a_reply_carries_the_orders_announced_for_its_blocks() {
        let reply = json!({"mid":"m2", "ordinal":2, "part_keys":["m2#0", "m2#1"],
            "part_orders":[{"part":"m2#0", "order":0}, {"part":"m2#1", "order":2}],
            "message":{"role":"assistant", "content":[{"type":"text", "text":"Before"},
                {"type":"tool_use", "id":"c1", "name":"bash", "input":{}}]}});
        let orders = |raw: &Value| -> Vec<Option<u64>> {
            rows(std::slice::from_ref(raw), false).unwrap()[0].display["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| part.get(ORDER).and_then(Value::as_u64))
                .collect()
        };
        assert_eq!(orders(&reply), [Some(0), Some(2)]);
        let mut asked = reply.clone();
        asked["message"]["role"] = json!("user");
        asked["message"]["content"] = json!([{"type":"text", "text":"Hi"}]);
        assert_eq!(orders(&asked), [None]);
        // Facts that break the contract cost the reply its orders, never the
        // reply: a wrong type, a part left out, a part listed twice, a repeated
        // or descending order, or a key the entry doesn't hold.
        for broken in [
            json!([{"part":"m2#0", "order":"first"}]),
            json!([{"part":"m2#0", "order":0}]),
            json!([{"part":"m2#0", "order":0}, {"part":"m2#0", "order":1}]),
            json!([{"part":"m2#0", "order":1}, {"part":"m2#1", "order":1}]),
            json!([{"part":"m2#0", "order":2}, {"part":"m2#1", "order":1}]),
            json!([{"part":"m2#0", "order":0}, {"part":"m2#9", "order":1}]),
        ] {
            let mut malformed = reply.clone();
            malformed["part_orders"] = broken.clone();
            assert_eq!(orders(&malformed), [None, None], "{broken}");
        }
    }

    #[test]
    fn opaque_pruned_redacted_reasoning_keeps_its_existing_omission() {
        // The runner contract's opaque-reasoning example keeps a summary inside
        // redacted provider data. Pruning must not turn private payloads into display parts.
        let page = json!({
            "messages":[{"mid":"message-2", "ordinal":2, "part_keys":["p-0"], "message":{"role":"assistant", "content":[{
                "type":"redacted_reasoning",
                "data":"{\"id\":\"item-example\",\"summary\":[{\"text\":\"Consider the blue door.\",\"type\":\"summary_text\"}],\"type\":\"reasoning\"}",
                "provider_format":"example-item"
            }]}}],
            "pruned_reasoning":[{
                "mid":"message-2", "part":"p-0", "kind":"opaque_reasoning", "bytes":245,
                "sha256":"203f324596cf074ace9b366366d9ae49d079a8a62bf3a3fbe35f4fe8f888b53b"
            }]
        });
        let entries = page["messages"].as_array().unwrap();
        let pruning =
            serde_json::from_value::<Vec<PrunedReasoning>>(page["pruned_reasoning"].clone())
                .unwrap();
        for full in [false, true] {
            let ordinary = rows(entries, full).unwrap();
            let pruned = rows_with_pruned_reasoning(entries, full, &pruning).unwrap();
            assert_eq!(pruned[0].display["parts"], json!([]));
            assert_eq!(pruned[0].display["text"], "");
            assert_eq!(
                serde_json::to_vec(&pruned[0].display).unwrap(),
                serde_json::to_vec(&ordinary[0].display).unwrap()
            );
        }
    }

    /// OpenAI's reasoning is stored encrypted, with a readable summary the runner
    /// serves beside the message. The summary shows as a reasoning part in the
    /// block's place, keyed by its stored position; the block itself never shows,
    /// and reasoning the runner pruned stays hidden.
    #[test]
    fn a_private_reasoning_block_shows_only_through_its_served_summary() {
        let content = json!([
            {"type":"redacted_reasoning", "provider_format":"open_ai_responses",
                "data":"{\"type\":\"reasoning\",\"encrypted_content\":\"opaque\"}"},
            {"type":"text", "text":"It's 2026."},
        ]);
        let mut summarized = entry(content.clone());
        summarized["part_keys"] = json!(["p-0", "p-1"]);
        summarized["reasoning_summaries"] = json!([{"part": 0, "text": "Checked the year."}]);
        let kinds_of = |rows: &[Row]| -> Vec<(String, String)> {
            rows[0].display["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|part| {
                    let text = part["text"].as_str().unwrap_or_default().to_owned();
                    (part["type"].as_str().unwrap().to_owned(), text)
                })
                .collect()
        };
        let shown = rows(std::slice::from_ref(&summarized), false).unwrap();
        assert_eq!(
            kinds_of(&shown),
            [
                ("reasoning".to_owned(), "Checked the year.".to_owned()),
                ("text".to_owned(), "It's 2026.".to_owned())
            ]
        );
        assert_eq!(shown[0].display["parts"][0][PART_KEY], "0");
        assert!(!shown[0].display.to_string().contains("opaque"));
        // Without a summary the block stays hidden, as before.
        let plain = rows(&[entry(content)], false).unwrap();
        assert_eq!(
            kinds_of(&plain),
            [("text".to_owned(), "It's 2026.".to_owned())]
        );
        // A summary names only a block that would otherwise be hidden.
        let mut misplaced = summarized.clone();
        misplaced["reasoning_summaries"] = json!([{"part": 1, "text": "Not this."}]);
        assert_eq!(
            kinds_of(&rows(&[misplaced], false).unwrap()),
            [("text".to_owned(), "It's 2026.".to_owned())]
        );
        let pruning = vec![serde_json::from_value::<PrunedReasoning>(
            json!({"mid": "m12", "part": "p-0", "kind": kinds::REASONING, "bytes": 64,
                "sha256": "0".repeat(64)}),
        )
        .unwrap()];
        let pruned = rows_with_pruned_reasoning(&[summarized], false, &pruning).unwrap();
        assert_eq!(
            kinds_of(&pruned),
            [("text".to_owned(), "It's 2026.".to_owned())]
        );
    }

    fn entry(content: Value) -> Value {
        json!({"mid":"m12", "ordinal":12, "message":{"role":"assistant", "content":content}})
    }

    #[test]
    fn broca_tool_call_page_vector_matches_opencode_shape_without_result_bodies() {
        let vector: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/broca/broca-tool-calls-v1.json"
        ))
        .unwrap();
        let mapped = rows(
            vector["brocaSessionRead"]["messages"].as_array().unwrap(),
            false,
        )
        .unwrap();
        let actual: Vec<Value> = mapped
            .into_iter()
            .map(|row| {
                let mut value = row.display;
                value["messageId"] = json!(row.mid);
                value["ordinal"] = json!(row.ordinal);
                value
            })
            .collect();
        // The vector predates part identities and completion metadata. Keep the
        // published vector intact and add the new completion expectation here.
        let mut actual = json!(actual);
        assert_eq!(actual[1]["parts"][1][CALL_ID], "call_read_1");
        without_part_identity(&mut actual);
        let mut expected = vector["reply"]["messages"].clone();
        for row in expected.as_array_mut().unwrap() {
            if row["role"] == "assistant" {
                row["completion"] = json!("unknown");
            }
        }
        assert_eq!(actual, expected);
        let serialized = actual.to_string();
        assert!(!serialized.contains("RESULT-BODY"));
        assert!(!serialized.contains("\"content\""));
    }

    #[test]
    fn captured_broca_tool_blocks_serve_name_args_and_error_flag_without_body() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../tests/fixtures/broca/broca-session-read-tool-blocks-live.json"
        ))
        .unwrap();
        let mapped = rows(fixture["response"]["messages"].as_array().unwrap(), false).unwrap();
        let turn = &mapped[0].display;
        assert_eq!(mapped[0].ordinal, Some(8));
        assert_eq!(turn["blockSummaries"], json!(["read"]));
        let part = &turn["parts"][0];
        assert_eq!(part["tool"], "read");
        assert_eq!(part["argumentsTruncated"], false);
        let arguments: Value = serde_json::from_str(part["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(arguments["filePath"], ".");
        assert_eq!(part["isError"], true);
        // The stored error envelope counts as the text the model read.
        assert_eq!(part["outputBytes"], "tool plane unavailable".len());
        assert_eq!(turn["toolCalls"][0]["outputBytes"], part["outputBytes"]);
        assert_eq!(mapped[1].display["parts"], json!([]));
        assert!(
            !json!(mapped.iter().map(|row| &row.display).collect::<Vec<_>>())
                .to_string()
                .contains("tool plane unavailable")
        );
    }

    #[test]
    fn runner_parts_cap_arguments_drop_result_bodies_and_name_unknown_raw_kinds() {
        let large_body = "é".repeat(9_000);
        let mapped = rows(
            &[entry(json!([
                {"type":"tool_call", "name":"search", "input":{"query":"é".repeat(3_000)}},
                {"type":"tool_result", "content":large_body},
                {"type":"tool_result", "content":large_body, "is_error":true},
                {"type":"provider_trace", "trace":"opaque"},
            ]))],
            false,
        )
        .unwrap();
        let turn = &mapped[0].display;
        assert_eq!(turn["blockSummaries"], json!(["search"]));
        let parts = turn["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0]["arguments"].as_str().unwrap().len() <= ARGUMENT_BYTES);
        assert_eq!(parts[0]["argumentsTruncated"], true);
        assert_eq!(parts[0]["outputBytes"], large_body.len());
        assert!(parts[0].get("isError").is_none());
        assert_eq!(turn["toolCalls"][0]["arguments"], parts[0]["arguments"]);
        assert_eq!(
            parts[1],
            json!({"type":"text", "text":"{\"trace\":\"opaque\",\"type\":\"provider_trace\"}",
                PART_KEY:"3", PART_INDEX:3})
        );
        assert!(!turn.to_string().contains(&large_body));
    }

    #[test]
    fn unified_runner_projection_carries_reasoning_tool_file_and_injected_parts() {
        let mapped = rows(&[entry(json!([
            {"type":"text", "text":"visible"}, {"type":"reasoning", "text":"because"},
            {"type":"tool_call", "name":"read", "input":{"filePath":"README.md"}},
            {"type":"tool_result", "content":"ok"},
            {"type":"injected", "text":"<system-reminder>hide me</system-reminder>"},
            {"type":"file", "mime":"image/png", "filename":"proof.png", "byteCount":12, "width":3, "height":2},
            {"type":"redacted_reasoning", "data":"encrypted"},
        ]))], false).unwrap();
        let parts = mapped[0].display["parts"].as_array().unwrap();
        assert_eq!(
            parts
                .iter()
                .map(|part| part["type"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["text", "reasoning", "tool", "injected", "file"]
        );
        assert_eq!(parts[1]["text"], "because");
        assert_eq!(parts[2]["outputBytes"], 2);
        assert_eq!(parts[4]["width"], 3);
        assert_eq!(mapped[0].display["files"][0]["partIndex"], 5);
        assert!(!mapped[0].display.to_string().contains("encrypted"));
    }

    /// A photo Broca keeps as bytes is a file part with its type, size, pixel
    /// size and digest, never its stored block shown as text. A reference to one,
    /// as a read asking for `media_refs` serves it, is the same file part.
    #[test]
    fn a_stored_media_block_is_a_file() {
        for kind in ["media", "media_ref"] {
            let raw = entry(json!([{"type":kind, "kind":"image", "mime":"image/png",
                "sha256":"ab".repeat(32), "byte_size":3592, "width":640, "height":160}]));
            let display = &rows(&[raw], false).unwrap()[0].display;
            assert_eq!(display["parts"].as_array().unwrap().len(), 1, "{display}");
            assert_eq!(display["text"], "", "{kind}");
            let file = &display["files"][0];
            assert_eq!(file["mime"], "image/png", "{kind}");
            assert_eq!(file["sha256"], "ab".repeat(32), "{kind}");
            assert_eq!(
                (&file["byteCount"], &file["width"], &file["height"]),
                (&json!(3592), &json!(640), &json!(160)),
                "{kind}"
            );
        }
    }

    /// A row dated only by when the runner stored it, after the reply finished,
    /// starts no later than it finishes. A stored creation time is kept as is.
    #[test]
    fn a_row_dated_by_its_write_never_starts_after_it_finishes() {
        let mut raw = entry(json!(["answer"]));
        raw["written_at"] = json!(730);
        raw["completed_at"] = json!(720);
        assert_eq!(
            rows(&[raw.clone()], false).unwrap()[0].written_at,
            Some(720)
        );
        raw["completed_at"] = json!(740);
        assert_eq!(
            rows(&[raw.clone()], false).unwrap()[0].written_at,
            Some(730)
        );
        raw["created_at_ms"] = json!(750);
        raw["completed_at"] = json!(720);
        assert_eq!(rows(&[raw], false).unwrap()[0].written_at, Some(750));
    }

    #[test]
    fn timestamps_client_ids_unreadable_entries_and_missing_identity_are_explicit() {
        let mut raw = entry(json!(["answer"]));
        raw["message"]["createdAtMs"] = json!(700);
        raw["created_at_ms"] = json!(710);
        raw["message"]["completed_at"] = json!(720);
        raw["written_at"] = json!(730);
        raw["client_message_id"] = json!("phone-id");
        let mapped = rows(&[raw.clone()], false).unwrap();
        assert_eq!(mapped[0].written_at, Some(710));
        assert_eq!(mapped[0].display["completedAtMs"], 720);
        assert!(mapped[0].display.get("completion").is_none());
        assert_eq!(mapped[0].display["clientMessageId"], "phone-id");
        raw["completed_at_ms"] = json!(740);
        let mapped = rows(&[raw], false).unwrap();
        assert_eq!(mapped[0].written_at, Some(710));
        assert_eq!(mapped[0].display["completedAtMs"], 740);
        assert!(mapped[0].display.get("completion").is_none());
        let broken = json!({"mid":"broken", "ordinal":13, "message":{"content":false}});
        let mapped = rows(&[entry(json!([])), broken], false).unwrap();
        assert_eq!(mapped.len(), 2);
        assert_eq!(mapped[1].mid, "broken");
        assert_eq!(mapped[1].display["unreadable"], true);
        assert_eq!(
            rows(&[json!({"ordinal":14})], false).unwrap_err().code,
            "identity_unsupported"
        );
        let error = rows(&[json!({"mid":"m", "ordinal":"not-an-ordinal"})], false).unwrap_err();
        assert!(error.message.contains("not-an-ordinal") && error.message.contains("u64"));
    }

    #[test]
    fn exact_content_is_not_capped_and_pairs_results_by_id() {
        let input = json!({"query":"é".repeat(3_000)});
        let result = "result".repeat(4_000);
        let mapped = rows(
            &[entry(json!([
                {"type":"tool_call", "tool_call_id":"a", "name":"read", "input":input},
                {"type":"tool_result", "tool_call_id":"a", "output":result, "is_error":true},
            ]))],
            true,
        )
        .unwrap();
        assert_eq!(mapped[0].display["parts"][0]["arguments"], input);
        assert_eq!(mapped[0].display["parts"][0]["argumentsTruncated"], false);
        assert_eq!(mapped[0].display["parts"][0]["content"], result);
        assert_eq!(mapped[0].display["parts"][0]["isError"], true);
    }

    /// A Broca tool result's stored `output` envelope reads as the text the
    /// model was given, through the runner contract's own conversion: text as
    /// is, JSON as compact text, a denial as `denied: <reason>`, an error as its
    /// rendered lines, and pictures listed apart as file descriptors the apps
    /// fetch by digest. `outputBytes` counts that text. An envelope the
    /// conversion refuses is shown as stored.
    #[test]
    fn a_broca_tool_output_reads_as_the_model_was_given_it() {
        let png = "2bb3f6f7eb60006453f46d1a1f6fb72cb30be54fbe604d29a31a8a41cc0a5fe7";
        let picture = json!({"sha256":png, "mime":"image/png", "kind":"image",
            "byte_size":4749, "width":640, "height":160});
        let malformed = json!({"kind":"text", "text":"x", "extra":1});
        for (output, stored_error, content, error, media) in [
            (
                json!({"kind":"text", "text":"2026\n"}),
                false,
                "2026\n".to_owned(),
                false,
                json!(null),
            ),
            (
                json!({"kind":"json", "value":{"a":[1, 2]}}),
                false,
                r#"{"a":[1,2]}"#.to_owned(),
                false,
                json!(null),
            ),
            (
                json!({"kind":"denied", "reason":"input denied"}),
                false,
                "denied: input denied".to_owned(),
                true,
                json!(null),
            ),
            (
                json!({"kind":"error", "message":"tool plane unavailable", "code":"route_busy"}),
                true,
                "tool plane unavailable\ncode: route_busy".to_owned(),
                true,
                json!(null),
            ),
            (
                json!({"kind":"parts", "parts":[{"kind":"text", "text":"before"},
                    {"kind":"media", "media":picture}, {"kind":"text", "text":"after"}]}),
                false,
                "before\nafter".to_owned(),
                false,
                json!([{"type":"file", "mime":"image/png", "sha256":png, "byteCount":4749,
                    "width":640, "height":160}]),
            ),
            (
                malformed.clone(),
                false,
                malformed.to_string(),
                false,
                json!(null),
            ),
        ] {
            let blocks = json!([
                {"type":"tool_call", "tool_call_id":"a", "name":"read", "input":{}},
                {"type":"tool_result", "tool_call_id":"a", "output":output, "is_error":stored_error},
            ]);
            let exact = rows(&[entry(blocks.clone())], true).unwrap();
            let call = &exact[0].display["parts"][0];
            assert_eq!(call["content"], content, "{output}");
            assert_eq!(call["isError"], error, "{output}");
            assert_eq!(
                call.get("media").cloned().unwrap_or(json!(null)),
                media,
                "{output}"
            );
            let page = rows(&[entry(blocks)], false).unwrap();
            let row = &page[0].display["parts"][0];
            assert_eq!(row["outputBytes"], content.len(), "{output}");
            assert!(
                row.get("content").is_none() && row.get("media").is_none(),
                "{output}"
            );
        }
    }

    #[test]
    fn exact_arguments_keep_json_null_and_array_results_keep_only_text_blocks() {
        let mapped = rows(&[entry(json!([
            {"type":"tool_call", "name":"read", "input":null},
            {"type":"tool_result", "content":[{"type":"text", "text":"first"}, {"type":"image", "data":"private"}, {"type":"text", "text":"second"}]},
            {"type":"provider_trace", "trace":"unknown"},
            {"type":"file", "artifact_id":"artifact"},
        ]))], true).unwrap();
        let parts = mapped[0].display["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert!(parts[0]["arguments"].is_null());
        assert_eq!(parts[0]["content"], "firstsecond");
        assert_eq!(parts[1]["content"], "firstsecond");
        assert!(mapped[0].display.get("fullContentUnavailable").is_none());
        let missing = rows(&[entry(json!([{"type":"tool_call", "name":"read"}]))], true).unwrap();
        assert!(missing[0].display["fullContentUnavailable"]
            .as_str()
            .unwrap()
            .ends_with("for read"));
    }

    /// (row position, `partKey`, `partIndex`, `callId`) for each display part.
    fn identities(display: &Value) -> Vec<(usize, Value, Value, Value)> {
        display["parts"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(at, part)| {
                (
                    at,
                    part[PART_KEY].clone(),
                    part[PART_INDEX].clone(),
                    part[CALL_ID].clone(),
                )
            })
            .collect()
    }

    /// An exact read of a call that ended before its result was stored says
    /// it ended, and that its content isn't there yet. The call summary the
    /// row keeps beside its parts counts the same bytes.
    #[test]
    fn a_call_that_ended_before_its_result_is_stored_has_no_content_yet() {
        let mut message = entry(json!([
            {"type":"tool_call", "name":"read", "tool_call_id":"a", "input":{}},
            {"type":"tool_call", "name":"read", "tool_call_id":"b", "input":{}},
        ]));
        message["tool_times"] = json!([
            {"tool_call_id":"a", "finished_at":9, "outcome":"error", "output_bytes":12},
            {"tool_call_id":"b", "started_at":5},
        ]);
        for full in [false, true] {
            let mapped = rows(&[message.clone()], full).unwrap();
            let display = &mapped[0].display;
            let ended = &display["parts"][0];
            assert_eq!(ended["outputBytes"], 12, "{display}");
            assert_eq!(ended["isError"], true, "{display}");
            assert_eq!(ended["finishedAtMs"], 9, "{display}");
            assert!(ended.get("content").is_none(), "{display}");
            assert_eq!(display["toolCalls"][0]["outputBytes"], 12, "{display}");
            let running = &display["parts"][1];
            assert!(running.get("outputBytes").is_none(), "{display}");
            assert_eq!(display.get("fullContentUnavailable").is_some(), full);
        }
    }

    /// Encrypted reasoning and a turn end are stored but never shown, and a page read
    /// folds a tool result into its call (a full read shows it as its own part), so
    /// shown parts sit earlier in the row than in the stored message. The
    /// identities follow the stored message.
    #[test]
    fn part_identity_names_the_stored_block_not_the_row_position() {
        let content = json!([
            {"type":"redacted_reasoning", "data":"encrypted"},
            {"type":"reasoning", "text":"check the year"},
            {"type":"text", "text":""},
            {"type":"tool_call", "tool_call_id":"call_a", "name":"bash", "input":{"command":"date"}},
            {"type":"tool_result", "tool_call_id":"call_a", "content":"2026\n"},
            {"type":"turn_end"},
            {"type":"text", "text":"It is 2026."},
            {"type":"tool_call", "name":"read", "input":{"filePath":"x"}},
            {"type":"file", "mime":"image/png", "filename":"proof.png"},
        ]);
        let page = rows(&[entry(content.clone())], false).unwrap();
        let display = &page[0].display;
        let null = Value::Null;
        assert_eq!(
            identities(display),
            [
                (0, json!("1"), json!(1), null.clone()),
                (1, json!("2"), json!(2), null.clone()),
                (2, json!("3"), json!(3), json!("call_a")),
                (3, json!("6"), json!(6), null.clone()),
                // A call stored without an id has no `callId`, never an invented one.
                (4, json!("7"), json!(7), null.clone()),
                (5, json!("8"), json!(8), null.clone()),
            ]
        );
        assert_eq!(display["parts"][2]["outputBytes"], 5);
        assert_eq!(display["toolCalls"][0][CALL_ID], "call_a");
        assert!(display["toolCalls"][1].get(CALL_ID).is_none());
        // `files` keeps the shape it had: a `partIndex` and no `partKey`.
        assert_eq!(
            display["files"],
            json!([{"partIndex":8, "mime":"image/png", "filename":"proof.png"}])
        );

        // The full read shows the result as its own part, which lands on its call.
        let full = rows(&[entry(content)], true).unwrap();
        assert_eq!(
            identities(&full[0].display),
            [
                (0, json!("1"), json!(1), null.clone()),
                (1, json!("2"), json!(2), null.clone()),
                (2, json!("3"), json!(3), json!("call_a")),
                (3, json!("4"), json!(4), json!("call_a")),
                (4, json!("6"), json!(6), null.clone()),
                (5, json!("7"), json!(7), null.clone()),
            ]
        );
    }

    #[test]
    fn a_tool_result_in_a_later_message_lands_on_its_call_by_call_id() {
        let call = entry(json!([
            {"type":"text", "text":"Looking."},
            {"type":"tool_call", "tool_call_id":"call_b", "name":"read", "input":{}},
        ]));
        let result = json!({"mid":"m13", "ordinal":13, "message":{"role":"tool", "content":[
            {"type":"tool_result", "tool_call_id":"call_b", "output":"ok"}]}});
        let page = rows(&[call, result], false).unwrap();
        let tool = &page[0].display["parts"][1];
        assert_eq!(
            (&tool[CALL_ID], &tool[PART_KEY], &tool[PART_INDEX]),
            (&json!("call_b"), &json!("1"), &json!(1))
        );
        assert_eq!(page[0].display["toolCalls"][0][CALL_ID], "call_b");
        assert_eq!(page[1].display["parts"], json!([]));
    }

    #[test]
    fn the_unreadable_placeholder_part_carries_no_part_identity() {
        let broken = json!({"mid":"broken", "ordinal":13, "message":{"content":false}});
        let page = rows(&[broken], false).unwrap();
        let part = &page[0].display["parts"][0];
        assert_eq!(part["text"], "[Unreadable transcript entry]");
        for member in [PART_KEY, PART_INDEX, CALL_ID] {
            assert!(part.get(member).is_none(), "{member}: {part}");
        }
    }

    #[test]
    fn removing_part_identity_leaves_file_indexes_and_tool_arguments_alone() {
        let mut reply = json!({"messages":[{"parts":[
            {"type":"text", "text":"a", PART_KEY:"0", PART_INDEX:0},
            {"type":"file", PART_KEY:"1", PART_INDEX:1},
            {"type":"tool", CALL_ID:"c", "arguments":{"parts":[{PART_KEY:"kept"}]}},
        ], "toolCalls":[{"name":"read", CALL_ID:"c"}]}]});
        without_part_identity(&mut reply);
        assert_eq!(
            reply,
            json!({"messages":[{"parts":[
                {"type":"text", "text":"a"},
                {"type":"file", PART_INDEX:1},
                {"type":"tool", "arguments":{"parts":[{PART_KEY:"kept"}]}},
            ], "toolCalls":[{"name":"read"}]}]})
        );
    }

    /// A decode error can quote the stored text, so a logged reason keeps the
    /// error's words and field names but none of its quoted values.
    #[test]
    fn a_logged_reason_cuts_quoted_values() {
        let error = serde_json::from_value::<Entry>(json!({
            "mid": "m1", "message": {"role": "user", "content": "the person's words"}}))
        .err()
        .unwrap()
        .to_string();
        assert!(error.contains("the person's words"), "{error}");
        let logged = without_quoted(&format!("its entry doesn't decode: {error}"));
        assert!(!logged.contains("person"), "{logged}");
        assert!(logged.contains("invalid type: string \"…\""), "{logged}");
        assert_eq!(without_quoted("unknown field `x`"), "unknown field `x`");
    }
}
