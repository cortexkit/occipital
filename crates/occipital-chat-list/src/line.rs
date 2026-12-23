//! Whether a watch still speaks.

/// How often a quiet watch gives a sign of life, in milliseconds.
const SIGN_MS: u64 = 20_000;

/// The line a watch comes over. It is told the time and never reads it: give
/// it a clock that goes on while the device sleeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Line {
    heard_ms: u64,
}

impl Line {
    /// The watch was opened, or said something.
    pub fn heard(&mut self, now_ms: u64) {
        self.heard_ms = now_ms;
    }

    /// Two signs of life are missing: open the watch again.
    pub fn is_silent(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.heard_ms) > 2 * SIGN_MS + SIGN_MS / 4
    }
}
