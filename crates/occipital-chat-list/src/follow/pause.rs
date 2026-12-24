//! How long to wait before something that failed is asked again, and what an
//! app hears of it meanwhile.

use super::{Failure, Millis};

const FIRST: Millis = 1_000;
/// The service serves only so many watches at a time, for all of an app's
/// chats. One needs a while to become free.
const FIRST_WITHOUT_ROOM: Millis = 5_000;
const LONGEST: Millis = 60_000;

/// What the service answers when it has no room for one more watch, and what
/// a paired computer's link does.
const NO_ROOM: [&str; 2] = ["watch_capacity", "fed_subscription_limit"];

/// A pause that doubles each time it is taken, up to a minute.
#[derive(Debug)]
struct Pause(Millis);

impl Pause {
    fn next(&mut self) -> Millis {
        let now = self.0;
        self.0 = (now * 2).min(LONGEST);
        now
    }
}

/// The failures in a row of a read, or of a chat's watch.
#[derive(Debug, Default)]
pub(super) struct Failing {
    times: u32,
    last: Option<Failure>,
    pause: Option<Pause>,
    without_room: Option<Pause>,
}

impl Failing {
    /// One more. Says how long to wait. `failure` is `None` when nobody said
    /// why.
    pub(super) fn fail(&mut self, failure: Option<Failure>) -> Millis {
        self.times += 1;
        let no_room = matches!(&failure, Some(Failure::Refused { code, .. })
            if NO_ROOM.contains(&code.as_str()));
        if failure.is_some() {
            self.last = failure;
        }
        if no_room {
            let pause = self.without_room.get_or_insert(Pause(FIRST_WITHOUT_ROOM));
            return pause.next();
        }
        self.without_room = None;
        self.pause.get_or_insert(Pause(FIRST)).next()
    }

    /// Something came after all. The pauses go on where they were: a service
    /// may end each watch right after its first answer.
    pub(super) fn heard(&mut self) {
        self.last = None;
    }

    pub(super) fn times(&self) -> u32 {
        self.times
    }

    /// The last failure, once the first pause didn't help.
    pub(super) fn trouble(&self) -> Option<&Failure> {
        self.last.as_ref().filter(|_| self.times > 1)
    }
}

/// Until when a watch or a read may say nothing.
#[derive(Debug)]
pub(super) struct Quiet {
    /// From this moment on it is silent, to be woken then.
    pub(super) until: Millis,
}

/// [`Line`] calls a watch silent that says nothing for longer than this.
///
/// [`Line`]: crate::Line
const SILENT_AFTER: Millis = 45_000;

/// The app has a deadline for every read and always answers it, with a failure
/// if nothing else. So this only catches an app that forgot one, and is longer
/// than any deadline together with the wait for a turn: a read that a slow
/// network still brings must not be asked again meanwhile, or it never ends.
const READ_FORGOTTEN_AFTER: Millis = 180_000;

impl Quiet {
    /// A watch that said something now.
    pub(super) fn since(now: Millis) -> Self {
        Self {
            until: now.saturating_add(SILENT_AFTER + 1),
        }
    }

    /// A read that is asked now.
    pub(super) fn of_a_read(now: Millis) -> Self {
        Self {
            until: now.saturating_add(READ_FORGOTTEN_AFTER),
        }
    }

    pub(super) fn is_silent(&self, now: Millis) -> bool {
        now >= self.until
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Line;

    fn refused(code: &str) -> Option<Failure> {
        Some(Failure::Refused {
            code: code.into(),
            message: String::new(),
            detail: None,
        })
    }

    #[test]
    fn each_pause_is_twice_the_last_one_up_to_a_minute() {
        let mut failing = Failing::default();
        let waits: Vec<Millis> = (0..8).map(|_| failing.fail(refused("busy"))).collect();
        assert_eq!(
            waits,
            [1, 2, 4, 8, 16, 32, 60, 60].map(|seconds| seconds * 1_000)
        );
    }

    #[test]
    fn a_service_without_room_gets_more_time() {
        let mut failing = Failing::default();
        let waits = NO_ROOM.map(|code| failing.fail(refused(code)));
        assert_eq!(waits, [5_000, 10_000]);
        assert_eq!(failing.fail(refused("busy")), 1_000);
        assert_eq!(failing.fail(refused(NO_ROOM[0])), 5_000);
    }

    #[test]
    fn the_app_is_woken_at_the_first_moment_a_line_is_silent() {
        let quiet = Quiet::since(7);
        let mut line = Line::default();
        line.heard(7);
        for (at, silent) in [(quiet.until - 1, false), (quiet.until, true)] {
            assert_eq!((quiet.is_silent(at), line.is_silent(at)), (silent, silent));
        }
    }
}
