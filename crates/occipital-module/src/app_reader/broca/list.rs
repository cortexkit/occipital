//! What the chat list (`crate::app_reader::chat_list`) takes from a session's
//! source beside its pages.

use std::sync::Arc;

use serde_json::Value;

use super::{BrocaSource, EventStream, LiveOptIns};
use crate::app_reader::Guard as _;
use occipital_app_reader::source::ReadError;

/// The group of a runner that can tell a chat's events without the words of a
/// reply as it is written (`session.subscribe {lanes}`, runner contract 0.10.130).
pub(crate) const QUIET: &str = "subscribe_lanes";

/// What a session's agent is set up with, as last read from its plan.
#[derive(Clone, Debug, Default)]
pub(crate) struct Manner {
    /// The tool it talks to the person through.
    pub tool: Option<&'static str>,
    /// The word it ends a turn with.
    pub closing_word: Option<Arc<str>>,
}

/// The run in progress as the head last named it.
#[derive(Clone, Debug, Default)]
pub(crate) struct RunNow {
    pub turn: Option<String>,
    pub rich_ui: Option<Value>,
    pub reply_method: Option<&'static str>,
}

impl BrocaSource {
    /// The session's live events for the list alone. A page read after this
    /// returns holds everything that ended before them, so nothing falls
    /// between the two. Without `words` only what was stored, began or ended is
    /// told, if the runner can leave them out ([`QUIET`]).
    pub(crate) async fn follow(&self, words: bool) -> Result<Box<dyn EventStream>, ReadError> {
        // The last subscription may have ended with the runner, and the same
        // build can offer something else after a restart with other settings.
        *self.describe.guard() = None;
        // A runner that just started may be too busy to answer. Without its
        // answer the subscription asks for no order of blocks, and for as long as
        // it lasts, an entry's id changes when its live block is stored. So the
        // caller tries again instead.
        let describe = self.asked_describe().await?;
        let declares = |group: &str| describe.as_ref().is_some_and(|d| d.declares(group));
        let opt_ins = LiveOptIns {
            live_ids: declares(cortexkit_role_llm_runner::capabilities::LIVE_IDS),
            block_order: declares(cortexkit_role_llm_runner::capabilities::BLOCK_ORDER),
            words: words || !declares(QUIET),
        };
        let runner = self.runner();
        crate::app_reader::observe::remote(
            &runner,
            "session.subscribe",
            self.route.subscribe(opt_ins),
        )
        .await
    }

    /// Keeps the notice a live `notice_delivered` event carries. The agent got
    /// it with the result of a call that is stored already, so no page read
    /// would find it before the next message.
    pub(crate) fn keep_notice(&self, event: &Value) {
        let reference = self.resolved.guard().reference.clone();
        let slot = self.notices.guard().clone();
        let notice = crate::notices::from_event(event, &reference.runner, &reference.session);
        if let (Some(notices), Some(notice)) = (slot.get(), notice) {
            notices.seen(vec![notice]);
        }
    }

    /// Waits until the calls of the pages read so far can be looked up.
    pub(crate) async fn calls_kept(&self) {
        let slot = self.call_pins.guard().clone();
        if let Some(pins) = slot.get() {
            pins.kept().await;
        }
    }

    /// Whether the session's runner lets this module take back a message that
    /// waits there.
    pub(crate) async fn takes_back(&self) -> bool {
        use cortexkit_role_llm_runner::capabilities::{RETRACT, RETRACT_OWN_SEND};
        self.describe()
            .await
            .is_some_and(|d| d.declares(RETRACT) && d.declares(RETRACT_OWN_SEND))
    }

    /// Whether the agent works, and since when, as the last head read says.
    pub(crate) fn activity_now(&self) -> Option<(&'static str, i64)> {
        *self.activity.guard()
    }

    /// Whether the session's runner serves "Stop everything", or `None` while its
    /// description can't be read.
    pub(crate) async fn stops_all(&self) -> Option<bool> {
        let describe = self.describe().await?;
        Some(describe.declares(cortexkit_role_llm_runner::capabilities::STOP_ALL))
    }

    pub(crate) fn run_now(&self) -> RunNow {
        self.running.guard().clone()
    }

    /// Whether the session's runner says that it serves `group`.
    pub(crate) async fn declares(&self, group: &str) -> bool {
        let describe = self.describe().await;
        describe.is_some_and(|describe| describe.declares(group))
    }

    /// How the session's agent talks, read again when the kept answer is old.
    /// Without an answer in time the kept one stands, and without one a `say`
    /// counts as the agent's message, as on a page.
    pub(crate) async fn manner(&self) -> Manner {
        match self.read_plan_facts(Some(super::PLAN_WAIT)).await {
            Ok(facts) => Manner {
                tool: facts.tool,
                closing_word: facts.turn_end_word,
            },
            Err(_) => Manner {
                tool: Some(crate::app_reader::message_tool::SAY),
                closing_word: None,
            },
        }
    }
}
