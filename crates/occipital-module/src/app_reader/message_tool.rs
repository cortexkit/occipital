//! Whether a chat's agent talks to the person through prefrontal's `say`
//! tool. Where it does, its calls are drawn as the agent's messages
//! (`occipital_app_reader::say`), and `session.details` names the tool as
//! `messageTool`, so the apps offer their Simple view: there the agent's own
//! prose isn't drawn, so an agent without the tool would show nothing.
//!
//! The answer comes from the plan in force on the session, which lists every
//! tool the agent is given and the module that provides it. A `say` from any
//! other provider doesn't count.
//!
//! The same plan names the word that only ends a turn for such an agent
//! (runner contract §9.27), which marks the reply that only says it
//! (`occipital_app_reader::turn_end`), so both are kept together.
//!
//! A runner that declares `turn_end_stamp` (§9.32) says both on the session's
//! head, which every read of the chat begins with. For another runner the plan
//! view has to be read. It carries the whole system text, so it isn't read on
//! every page or details read: each session's answer is kept for [`FRESH`]. A persona
//! change, which is what gives or takes the tool, is rare, and the first read
//! after that sees it.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cortexkit_role_llm_runner::plan_view::PlanView;
use cortexkit_role_llm_runner::reply_method::ReplyMethod;
use cortexkit_role_llm_runner::turn_end_stamp::PlanReply;

/// The tool's name, which `session.details` names as the chat's message tool.
pub const SAY: &str = occipital_app_reader::say::TOOL;

/// The module that provides `say`, under both its names: it was renamed from
/// `prefrontal-core` to `prefrontal`, and a session whose plan was composed
/// before the rename names the old one until its plan is composed again.
const PROVIDERS: [&str; 2] = ["prefrontal", "prefrontal-core"];

/// How long a session's answer is kept before its plan is read again.
pub(crate) const FRESH: Duration = Duration::from_secs(60);

/// What a session's plan in force says about how its agent's replies draw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PlanFacts {
    /// The tool the agent talks to the person through: [`SAY`], or none.
    pub tool: Option<&'static str>,
    /// The word the agent ends a turn with once it has said everything
    /// through that tool, when the plan names one.
    pub turn_end_word: Option<Arc<str>>,
}

/// A session's kept answer, with when it was read; shared by every source
/// built for the session, since a plain read builds a fresh one each time.
pub(crate) type MessageToolSlot = Arc<Mutex<Option<(Instant, PlanFacts)>>>;

/// What `view` says: whether it gives the agent prefrontal's `say`, and the
/// word it ends a turn with.
pub(crate) fn from_plan(view: &PlanView) -> PlanFacts {
    let tool = view
        .tools
        .iter()
        .any(|tool| tool.name == SAY && PROVIDERS.contains(&tool.provider.as_str()))
        .then_some(SAY);
    PlanFacts {
        tool,
        turn_end_word: view.turn_end_word.as_deref().map(Arc::from),
    }
}

/// What a head says of the plan in force, or `None` before one is. A plan that
/// names a word tells its agent to end a turn with it after saying everything
/// through the tool, so it gives the tool, also where it names no method.
pub(crate) fn from_head(reply: Option<&PlanReply>) -> PlanFacts {
    let method = reply.and_then(|reply| reply.reply_method);
    let word = reply.and_then(|reply| reply.turn_end_word.as_ref()?.word());
    let has_tool = match method {
        Some(method) => method == ReplyMethod::Say,
        None => word.is_some(),
    };
    PlanFacts {
        tool: has_tool.then_some(SAY),
        turn_end_word: word.map(Arc::from),
    }
}

#[cfg(test)]
mod tests;
