//! Prefrontal's lifecycle states for delegated work and its executions.

use crate::words::capitalized;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Running,
    Done,
    /// Delivered and waiting for its owner's review.
    Delivered,
    /// Queued or not started yet.
    Waiting,
    /// Waiting on its owner, the Fonso, to decide or answer.
    OnOwner,
    /// An open worker with no model run live, rather than a queued launch.
    WorkerWaiting,
    Paused,
    Failed,
    Stopped,
    Skipped,
    Other,
}

impl Phase {
    /// A state and its plain name. Older work kinds have states of their own;
    /// keep those names, and leave an unfamiliar word as it came.
    pub fn classify(state: &str) -> (Self, &str) {
        use Phase::*;
        match state {
            "running" | "detached_running" | "completing" => (Running, "running"),
            "waiting" => (WorkerWaiting, state),
            "answered" | "done" | "settled" | "completed" | "merged" => (Done, state),
            "delivered" => (Delivered, state),
            "pending" | "detached_pending" => (Waiting, "pending"),
            "open" | "queued" | "starting" => (Waiting, state),
            "parked" | "awaiting_owner" | "approval" | "clarify" | "mint_pending"
            | "awaiting_rulings" | "awaiting_approval" | "awaiting_decisions" | "ready" => {
                (OnOwner, state)
            }
            "paused" => (Paused, state),
            "failed" | "error" => (Failed, "failed"),
            "cancelled" | "interrupt" | "interrupted" => (Stopped, "stopped"),
            "discarded" | "rejected" | "superseded" => (Stopped, state),
            "skipped" => (Skipped, state),
            _ => (Other, state),
        }
    }

    pub fn of(state: &str) -> Self {
        Self::classify(state).0
    }

    /// A worker may still be using its session even when waiting or paused.
    pub fn session_open(self) -> bool {
        matches!(self, Self::Running | Self::WorkerWaiting | Self::Paused)
    }

    pub fn over(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Stopped | Self::Skipped
        )
    }
}

/// Prefrontal's state word as a person reads it: "awaiting_owner" as "Awaiting
/// owner".
pub fn state_words(state: &str) -> String {
    capitalized(&Phase::classify(state).1.replace('_', " "))
}
