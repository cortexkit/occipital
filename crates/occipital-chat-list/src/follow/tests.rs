//! One test or more for each of the follower's rules, by its number.

/// A recording of Chat Views' own answers.
macro_rules! fixture {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../occipital-app-reader/test-vectors/",
            $path
        ))
    };
}

use super::service::{bytes, call_key, App, Service};
use super::shape::work;
use super::*;
use serde_json::{json, Map};

const LIMITS: Limits = Limits {
    read: 10,
    ahead: 5,
    held: 1_000,
};
const ONE: Screen = Screen(1);
const TWO: Screen = Screen(2);

fn end(view: View) -> Sees {
    Sees {
        view,
        at_end: true,
        between: None,
    }
}

/// A screen that holds its first line in place.
fn sees(first: &str, last: &str) -> Sees {
    Sees {
        view: View::Full,
        at_end: false,
        between: Some((first.into(), last.into())),
    }
}

/// A screen at the chat's end that has this in sight.
fn sees_at_the_end(first: &str, last: &str) -> Sees {
    Sees {
        at_end: true,
        ..sees(first, last)
    }
}

fn refused(code: &str) -> Failure {
    Failure::Refused {
        code: code.into(),
        message: "no".into(),
        detail: None,
    }
}

/// The names from `e{first}` to `e{last}`, as [`App::drawn`] writes them.
fn names(first: u64, last: u64) -> String {
    let names: Vec<String> = (first..=last).map(|at| format!("e{at}")).collect();
    names.join(" ")
}

/// An app beside the service, with everything answered at once unless a test
/// does it by hand.
struct Bench {
    app: App,
    service: Service,
    /// Up to which number the watch has told.
    told: u64,
}

impl Bench {
    fn new(entries: u64, limits: Limits) -> Self {
        Self {
            app: App::new(None, limits),
            service: Service::with(entries),
            told: 0,
        }
    }

    /// The whole chat's end on a screen, with nothing left to ask.
    fn shown(entries: u64, limits: Limits) -> Self {
        let mut bench = Self::new(entries, limits);
        bench.app.give(Event::Shows(ONE, end(View::Full)));
        bench.app.give(Event::Watch(true));
        bench.opens();
        bench.answers();
        bench.app.asked.clear();
        bench
    }

    fn watch(&self) -> &Ask {
        self.app.watch.as_ref().expect("there is a watch")
    }

    /// The watch's first answer.
    fn opens(&mut self) -> Output {
        let ask = self.watch().clone();
        self.told = self.service.n;
        let opening = self.service.says(&ask.what);
        self.app.give(Event::Notice(ask.id, bytes(&opening)))
    }

    fn tells(&mut self, moment: &super::service::Moment) -> Output {
        let ask = self.watch();
        let (id, What::Watch { view, .. }) = (ask.id, &ask.what) else {
            panic!("it's no watch");
        };
        let notice = self.service.tells(*view, self.told, moment);
        self.told = self.service.n;
        self.app.give(Event::Notice(id, bytes(&notice)))
    }

    fn sign(&mut self) -> Output {
        self.tells(&Default::default())
    }

    /// Answers one read.
    fn answer(&mut self) -> Output {
        let ask = self.app.reads.first().expect("something was asked").clone();
        let answer = self.service.says(&ask.what);
        self.app.give(Event::Answer(ask.id, Ok(bytes(&answer))))
    }

    fn answers(&mut self) {
        for _ in 0..100 {
            if self.app.reads.is_empty() {
                return;
            }
            self.answer();
        }
        panic!("it asks without end: {:?}", self.app.reads);
    }

    fn ends(&mut self, result: Result<(), Failure>) -> Output {
        let id = self.watch().id;
        self.app.give(Event::Ended(id, result))
    }

    fn fails(&mut self, failure: Failure) -> Output {
        let id = self.app.reads.first().expect("something was asked").id;
        self.app.give(Event::Answer(id, Err(failure)))
    }

    /// Wakes the follower when it wants to be woken, and says after how long.
    fn wakes(&mut self) -> Millis {
        let at = self.app.wake_at.expect("it wants to be woken");
        let after = at.saturating_sub(self.app.now);
        self.app.now = at;
        self.app.give(Event::Tick);
        after
    }

    /// What was asked for since the last time, without the watches.
    fn asked(&mut self) -> Vec<(Need, u32, Of)> {
        let asked = std::mem::take(&mut self.app.asked);
        asked
            .into_iter()
            .filter_map(|ask| match ask.what {
                What::Read { entries, of, .. } => Some((ask.need, entries, of)),
                What::Watch { .. } => None,
            })
            .collect()
    }

    fn drawn(&self) -> String {
        self.app.drawn(View::Full)
    }

    fn place(&self, id: &str) -> String {
        self.service.get(id).expect("it's there").place.clone()
    }
}

fn after(ask: &Ask) -> Option<&(String, u64)> {
    match &ask.what {
        What::Watch { after, .. } => after.as_ref(),
        What::Read { .. } => panic!("it's no watch"),
    }
}

/* ----------------------------------------------------------- 1. the watch */

#[test]
fn rule_1_the_watch_stands_whether_or_not_somebody_looks() {
    let mut bench = Bench::new(3, LIMITS);
    bench.app.give(Event::Tick);
    assert!(bench.app.watch.is_none(), "the app hasn't allowed one");
    bench.app.give(Event::Watch(true));
    assert_eq!(bench.watch().need, Need::Later);
    assert_eq!(after(bench.watch()), None);
    bench.opens();
    bench.app.give(Event::Shows(ONE, end(View::Simple)));
    let id = bench.watch().id;
    bench.app.give(Event::Leaves(ONE));
    assert_eq!(bench.watch().id, id);

    let out = bench.app.give(Event::Watch(false));
    assert_eq!(out.drop, [id]);
    assert_eq!(out.wake_at, None);
    bench.app.give(Event::Watch(true));
    let held = ("log 1".to_owned(), bench.service.n);
    assert_eq!(after(bench.watch()), Some(&held), "it goes on from there");
}

/* ------------------------------------------------------------ 2. the view */

#[test]
fn rule_2_one_screen_that_shows_everything_makes_the_watch_whole_for_good() {
    let watched = |bench: &Bench| match bench.watch().what {
        What::Watch { view, .. } => view,
        What::Read { .. } => panic!("it's no watch"),
    };
    let mut bench = Bench::new(30, LIMITS);
    bench.app.give(Event::Shows(ONE, end(View::Simple)));
    bench.app.give(Event::Watch(true));
    bench.opens();
    bench.answers();
    assert_eq!(watched(&bench), View::Simple);
    let simple = bench.app.drawn(View::Simple);

    let id = bench.watch().id;
    let out = bench.app.give(Event::Shows(ONE, end(View::Full)));
    assert_eq!(out.drop, [id]);
    assert!(!out.draw, "the screen keeps what it shows");
    assert_eq!(watched(&bench), View::Full);
    assert_eq!(bench.app.drawn(View::Simple), simple);
    assert!(bench.opens().draw);
    assert_eq!(bench.drawn(), names(21, 30));

    let id = bench.watch().id;
    bench.app.give(Event::Shows(ONE, end(View::Simple)));
    bench.app.give(Event::Leaves(ONE));
    assert_eq!(bench.watch().id, id);
}

/// A watch of the Simple view says nothing of the other entries, so those of the
/// copy would stay as they were for good.
#[test]
fn rule_2_a_whole_copy_is_watched_whole() {
    let bench = Bench::shown(30, LIMITS);
    let kept = bench.app.follow.keep(usize::MAX, usize::MAX);
    let mut again = App::new(Some(&kept), LIMITS);
    again.give(Event::Shows(ONE, end(View::Simple)));
    again.give(Event::Watch(true));
    let watch = again.watch.expect("there is a watch");
    assert!(matches!(
        watch.what,
        What::Watch {
            view: View::Full,
            after: Some(_),
            ..
        }
    ));
}

/* --------------------------------------------- 3. a missing notice, silence */

#[test]
fn rule_3_a_missing_notice_opens_the_watch_again_at_once_and_quietly() {
    let mut bench = Bench::shown(5, LIMITS);
    let n = bench.service.n;
    bench.service.adds("passage", "settled");
    bench.told = bench.service.n;
    let id = bench.watch().id;
    let out = bench.sign();
    assert_eq!(out.drop, [id]);
    assert_eq!(after(bench.watch()), Some(&("log 1".to_owned(), n)));
    assert!(bench.app.follow.trouble().is_none());
    bench.opens();
    assert_eq!(bench.drawn(), names(1, 6));

    // The new watch leaves something out, too. Asking at once didn't help.
    bench.told += 1;
    bench.sign();
    assert!(bench.app.watch.is_none());
    assert_eq!(bench.wakes(), 1_000);
    assert!(bench.app.watch.is_some());
}

#[test]
fn rule_3_a_silent_watch_is_opened_again() {
    let mut bench = Bench::shown(5, LIMITS);
    bench.app.now += 20_000;
    bench.sign();
    let id = bench.watch().id;
    assert_eq!(bench.wakes(), 45_001);
    assert_ne!(bench.watch().id, id);
    assert!(bench.app.follow.trouble().is_none());
    // One that never answers is given up as well.
    let id = bench.watch().id;
    bench.wakes();
    assert_ne!(bench.app.watch.as_ref().map(|ask| ask.id), Some(id));
}

/// The app's own deadline for a read can be longer than a watch may be silent,
/// for a computer behind a slow network.
#[test]
fn rule_3_a_slow_read_is_not_asked_again_while_the_app_waits_for_it() {
    let mut bench = Bench::shown(40, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e31", "e33")));
    bench.app.asked.clear();
    for _ in 0..8 {
        bench.app.now += 20_000;
        let out = bench.sign();
        assert!(out.drop.is_empty() && bench.asked().is_empty());
    }
    bench.answer();
    assert_eq!(bench.drawn(), names(21, 40));
}

/* ------------------------------------------------ 4. early and late answers */

#[test]
fn rule_4_an_early_answer_counts_once_the_watch_has_come_that_far() {
    let mut bench = Bench::shown(40, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e31", "e33")));
    let moment = bench.service.adds("passage", "settled");
    let out = bench.answer();
    assert!(!out.draw && out.asks.is_empty());
    assert_eq!(bench.drawn(), names(31, 40));
    bench.tells(&moment);
    assert_eq!(bench.drawn(), names(21, 41));
    assert_eq!(bench.asked().len(), 1, "it was asked once");
}

#[test]
fn rule_4_what_was_asked_before_the_watch_was_opened_again_is_asked_anew() {
    let mut bench = Bench::shown(40, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e31", "e33")));
    let old = bench.app.reads[0].clone();
    let answer = bytes(&bench.service.says(&old.what));
    bench.told += 1;
    let out = bench.sign();
    assert!(out.drop.contains(&old.id));
    bench.opens();
    bench.app.give(Event::Answer(old.id, Ok(answer)));
    assert_eq!(bench.drawn(), names(31, 40));
    assert_eq!(bench.app.reads[0].what, old.what);
    bench.answer();
    assert_eq!(bench.drawn(), names(21, 40));
}

/* --------------------------------------------------------- 5. what is read */

#[test]
fn rule_5_what_comes_next_is_asked_for_when_a_screen_comes_near_it() {
    let mut bench = Bench::shown(100, LIMITS);
    assert_eq!(bench.drawn(), names(91, 100));
    // Five entries are above e96, and four above e95.
    bench.app.give(Event::Shows(ONE, sees("e96", "e97")));
    assert!(bench.asked().is_empty());
    bench.app.give(Event::Shows(ONE, sees("e95", "e97")));
    let before = Of::Before(bench.place("e91"));
    assert_eq!(bench.asked(), [(Need::Near, 10, before)]);
    bench.app.give(Event::Shows(ONE, sees("e94", "e96")));
    bench.sign();
    assert!(bench.asked().is_empty(), "it is asked for already");
    bench.answer();
    assert_eq!(bench.drawn(), names(81, 100));
    assert!(bench.asked().is_empty());
}

/// A copy on disk may hold less than a screen shows.
#[test]
fn rule_5_a_screen_at_the_end_gets_a_whole_page() {
    let bench = Bench::shown(100, LIMITS);
    let kept = bench.app.follow.keep(3, usize::MAX);
    let mut again = Bench::new(100, LIMITS);
    again.app = App::new(Some(&kept), LIMITS);
    again.app.give(Event::Shows(ONE, end(View::Full)));
    again.app.give(Event::Watch(true));
    again.opens();
    assert_eq!(again.drawn(), names(98, 100));
    let before = Of::Before(bench.place("e98"));
    assert_eq!(again.asked(), [(Need::OnScreen, 10, before)]);
    again.answers();
    assert_eq!(again.drawn(), names(88, 100));
}

#[test]
fn rule_5_what_is_most_needed_is_asked_for_first() {
    let mut bench = Bench::shown(100, LIMITS);
    for first in ["e92", "e82"] {
        bench.app.give(Event::Shows(TWO, sees(first, first)));
        bench.answers();
    }
    bench.app.give(Event::Shows(ONE, sees("e93", "e94")));
    // The service has forgotten what changed, so only the newest entries are
    // sure. The first screen is near what is old, the second in the middle of
    // it.
    bench.service.starts_anew();
    bench.ends(Ok(()));
    bench.wakes();
    bench.asked();
    bench.opens();
    let on_screen = Of::From(bench.place("e82"));
    let near = Of::Before(bench.place("e91"));
    assert_eq!(
        bench.asked(),
        [(Need::OnScreen, 10, on_screen), (Need::Near, 10, near)]
    );
}

#[test]
fn rule_5_an_entry_whose_words_dont_fit_together_is_read_whole() {
    let mut bench = Bench::shown(5, LIMITS);
    // These words belong to a version of e4 that the app has never seen.
    bench.service.writes("e4", " and");
    let moment = bench.service.writes("e4", " more");
    bench.tells(&moment);
    let entries = Of::Entries(vec!["e4".into()]);
    assert_eq!(bench.asked(), [(Need::OnScreen, 1, entries)]);
    bench.sign();
    assert!(bench.asked().is_empty(), "it is asked for already");
    bench.answer();
    let entry = bench.app.follow.held().entry("e4");
    assert_eq!(entry.and_then(Entry::text), Some("a and more"));
}

#[test]
fn rule_5_an_old_part_is_read_again_where_it_is_on_a_screen() {
    let mut bench = Bench::shown(60, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e52", "e53")));
    bench.answers();
    bench.app.give(Event::Shows(ONE, sees("e42", "e43")));
    bench.answers();
    assert_eq!(bench.drawn(), names(21, 60));
    bench.asked();

    bench.service.writes("e43", "!");
    bench.service.starts_anew();
    bench.ends(Ok(()));
    bench.wakes();
    bench.opens();
    assert_eq!(
        bench.asked(),
        [(Need::OnScreen, 10, Of::From(bench.place("e42")))]
    );
    bench.answers();
    let text = |id| bench.app.follow.held().entry(id).and_then(Entry::text);
    assert_eq!(text("e43"), Some("a!"));
    assert!(
        bench.app.asked.len() < 4,
        "not the whole chat is read again"
    );
}

#[test]
fn rule_5_nothing_is_read_for_a_chat_that_no_screen_shows() {
    let mut bench = Bench::shown(100, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e91", "e93")));
    let id = bench.app.reads[0].id;
    let out = bench.app.give(Event::Leaves(ONE));
    assert_eq!(out.drop, [id]);
    bench.asked();
    for _ in 0..3 {
        let moment = bench.service.adds("passage", "settled");
        bench.tells(&moment);
    }
    assert!(bench.asked().is_empty());
}

/// 400 calls stand under one line. The line is all there is to see, so the
/// screen names the oldest and the newest call that is held.
#[test]
fn rule_5_a_long_fold_takes_few_questions() {
    let limits = Limits {
        read: 30,
        ahead: 10,
        held: 10_000,
    };
    let folds = |bench: &mut Bench| {
        for _ in 0..100 {
            let runs = bench.app.follow.held().runs(View::Full);
            let entries = &runs.last().expect("the end is held").entries;
            let ends = entries.first().zip(entries.last()).expect("not empty");
            let sees = sees(&ends.0.id, &ends.1.id);
            bench.app.give(Event::Shows(ONE, sees));
            if bench.app.reads.is_empty() {
                return;
            }
            bench.answer();
        }
        panic!("it asks without end");
    };
    let mut bench = Bench::shown(430, limits);
    folds(&mut bench);
    let asked: Vec<u32> = bench
        .asked()
        .iter()
        .map(|(_, entries, _)| *entries)
        .collect();
    assert_eq!(asked, [30, 60, 120, 200]);
    assert_eq!(bench.drawn(), names(1, 430));
}

#[test]
fn rule_5_a_screen_that_moves_on_asks_for_one_answers_worth_again() {
    let mut bench = Bench::shown(400, LIMITS);
    // Nothing but a fold for two answers, and then something to read.
    for (first, entries) in [(391, 10), (381, 20), (361, 40)] {
        bench
            .app
            .give(Event::Shows(ONE, sees(&format!("e{first}"), "e400")));
        let asked: Vec<u32> = bench
            .asked()
            .iter()
            .map(|(_, entries, _)| *entries)
            .collect();
        assert_eq!(asked, [entries]);
        bench.answer();
    }
    assert_eq!(bench.drawn(), names(321, 400));
    // The other direction has a count of its own.
    bench.app.give(Event::Shows(ONE, sees("e340", "e342")));
    assert!(bench.asked().is_empty());
    bench.app.give(Event::Shows(ONE, sees("e322", "e324")));
    let before = Of::Before(bench.place("e321"));
    assert_eq!(bench.asked(), [(Need::Near, 10, before)]);
}

/// A drawing takes a moment. Until the app has drawn an answer, it may say again
/// what the screen showed before that.
#[test]
fn rule_5_a_screen_that_says_the_same_again_hasnt_moved() {
    let mut bench = Bench::shown(400, LIMITS);
    for (first, entries) in [("e391", 10), ("e381", 20), ("e361", 40)] {
        bench.app.give(Event::Shows(ONE, sees(first, "e400")));
        let asked: Vec<u32> = bench.asked().iter().map(|(_, many, _)| *many).collect();
        assert_eq!(asked, [entries]);
        bench.answer();
        let out = bench.app.give(Event::Shows(ONE, sees(first, "e400")));
        assert!(out.asks.is_empty() && out.drop.is_empty() && !out.draw);
    }
}

/// A chat of ten messages is kept. Five more come, and then one turn with a
/// sentence and thirty calls. The service has started anew, so its watch brings
/// only the newest thirty entries. The app draws the calls as one line, with the
/// old messages right above it.
#[test]
fn rule_5_a_gap_in_sight_at_the_chats_end_closes_without_a_scroll() {
    let limits = Limits {
        read: 30,
        ahead: 10,
        held: 1_000,
    };
    let kept = Bench::shown(10, limits).app.follow.keep(200, usize::MAX);
    let mut bench = Bench::new(46, limits);
    bench.service.starts_anew();
    bench.app = App::new(Some(&kept), limits);
    bench.app.give(Event::Shows(ONE, end(View::Full)));
    bench.app.give(Event::Watch(true));
    bench.opens();
    let drawn = format!("{} - {}", names(1, 10), names(17, 46));
    assert_eq!(bench.drawn(), drawn);
    assert!(bench.asked().is_empty(), "thirty may fill the screen");

    let shows = || Event::Shows(ONE, sees_at_the_end("e9", "e46"));
    bench.app.give(shows());
    let from = Of::From(bench.place("e9"));
    assert_eq!(bench.asked(), [(Need::OnScreen, 30, from)]);
    bench.answer();
    // The dash is no gap here: what is above it is held, but old.
    let drawn = format!("{} - {}", names(1, 8), names(9, 46));
    assert_eq!(bench.drawn(), drawn);
    // The old messages above the screen are near it, and are read again as they
    // are for a screen that scrolls.
    let before = Of::Before(bench.place("e9"));
    assert_eq!(bench.asked(), [(Need::Near, 30, before)]);
    bench.answers();
    assert_eq!(bench.drawn(), names(1, 46));
    bench.app.give(shows());
    bench.sign();
    assert!(bench.asked().is_empty());
}

/// How many entries are held at the end says nothing about how many lines they
/// make.
#[test]
fn rule_5_a_gap_right_above_a_long_fold_at_the_end_takes_one_read() {
    let limits = Limits {
        read: 30,
        ahead: 10,
        held: 10_000,
    };
    let mut bench = Bench::shown(310, limits);
    for first in ["e281", "e251", "e191"] {
        bench.app.give(Event::Shows(ONE, sees(first, "e310")));
        bench.answer();
    }
    bench.app.give(Event::Find(Target::Entry("e50".into())));
    bench.answer();
    let drawn = format!("{} - {}", names(35, 64), names(71, 310));
    assert_eq!(bench.drawn(), drawn);
    bench.asked();

    bench
        .app
        .give(Event::Shows(ONE, sees_at_the_end("e60", "e310")));
    bench.answers();
    let from = Of::From(bench.place("e65"));
    assert_eq!(bench.asked(), [(Need::OnScreen, 30, from)]);
    assert_eq!(bench.drawn(), names(35, 310));
}

#[test]
fn rule_5_a_screen_at_the_end_with_nothing_missing_asks_for_nothing() {
    // The whole chat is held.
    let mut bench = Bench::shown(8, LIMITS);
    bench
        .app
        .give(Event::Shows(ONE, sees_at_the_end("e2", "e8")));
    bench.sign();
    assert!(bench.asked().is_empty());

    // Words and entries come in, and the screen goes along with them, once
    // before and once after it has said so.
    let mut bench = Bench::shown(100, LIMITS);
    for last in 100..130 {
        let shows = sees_at_the_end(&format!("e{}", last - 2), &format!("e{last}"));
        bench.app.give(Event::Shows(ONE, shows));
        for _ in 0..3 {
            let moment = bench.service.writes(&format!("e{last}"), " more");
            bench.tells(&moment);
        }
        let moment = bench.service.adds("passage", "writing");
        bench.tells(&moment);
        assert!(bench.asked().is_empty(), "at e{last}");
    }
    assert_eq!(bench.drawn(), names(91, 130));
}

/// The newest entries are all work, which the Simple view leaves out. A screen
/// there has the last message in sight that is held, and more were said since.
#[test]
fn rule_5_a_gap_right_below_the_last_thing_in_sight_closes_at_the_chats_end() {
    let limits = Limits { read: 2, ..LIMITS };
    let mut bench = Bench::shown(30, limits);
    bench.app.give(Event::Shows(TWO, end(View::Simple)));
    bench.app.give(Event::Leaves(ONE));
    bench.answers();
    for _ in 31..=35 {
        bench.service.adds("passage", "settled");
    }
    bench.service.starts_anew();
    bench.ends(Ok(()));
    let shows = Sees {
        view: View::Simple,
        ..sees_at_the_end("e27", "e30")
    };
    bench.app.give(Event::Shows(TWO, shows));
    bench.wakes();
    bench.opens();
    assert!(bench.app.drawn(View::Simple).ends_with("e27 e30 -"));
    bench.answers();
    let drawn = bench.app.drawn(View::Simple);
    assert!(drawn.ends_with("e27 e30 e33"), "{drawn}");
}

/// What comes below is held already, and the screen goes on to it by itself.
#[test]
fn rule_5_nothing_is_asked_for_below_a_screen_at_the_end() {
    let mut bench = Bench::shown(100, LIMITS);
    bench.app.give(Event::Find(Target::Entry("e31".into())));
    bench.answer();
    bench.asked();
    bench
        .app
        .give(Event::Shows(ONE, sees_at_the_end("e31", "e33")));
    assert!(bench.asked().is_empty());
    bench.app.give(Event::Shows(ONE, sees("e31", "e33")));
    let from = Of::From(bench.place("e36"));
    assert_eq!(bench.asked(), [(Need::Near, 10, from)]);
}

/* -------------------------------------------------- 6. going to some place */

#[test]
fn rule_6_a_place_is_read_around_and_the_hole_closes_from_the_readers_side() {
    let mut bench = Bench::shown(100, LIMITS);
    bench.app.give(Event::Find(Target::Message("m10".into())));
    let around = Of::Around(Target::Message("m10".into()));
    assert_eq!(bench.asked(), [(Need::OnScreen, 10, around)]);
    let out = bench.answer();
    assert_eq!(out.found, Some(Found::Here("e31".into())));
    let drawn = format!("{} - {}", names(26, 35), names(91, 100));
    assert_eq!(bench.drawn(), drawn);
    assert!(bench.asked().is_empty(), "the hole stays");

    bench.app.give(Event::Shows(ONE, sees("e31", "e33")));
    let from = Of::From(bench.place("e36"));
    assert_eq!(bench.asked(), [(Need::Near, 10, from)]);
    bench.answers();
    let drawn = format!("{} - {}", names(26, 45), names(91, 100));
    assert_eq!(bench.drawn(), drawn);
    // Coming from the other side.
    bench.app.give(Event::Shows(ONE, sees("e92", "e94")));
    let before = Of::Before(bench.place("e91"));
    assert_eq!(bench.asked(), [(Need::Near, 10, before)]);
}

/// A notice about one of the Fonso's messages knows nothing but its call.
#[test]
fn rule_6_a_call_is_found_by_its_key() {
    let mut bench = Bench::shown(100, LIMITS);
    let call = Target::Call(call_key("e32"));
    bench.app.give(Event::Find(call.clone()));
    let around = Of::Around(call.clone());
    assert_eq!(bench.asked(), [(Need::OnScreen, 10, around)]);
    assert_eq!(bench.answer().found, Some(Found::Here("e32".into())));
    let out = bench.app.give(Event::Find(call));
    assert_eq!(out.found, Some(Found::Here("e32".into())), "it's held now");
    bench.app.give(Event::Find(Target::Call("nothing".into())));
    assert_eq!(bench.answer().found, Some(Found::Gone));
}

#[test]
fn rule_6_a_place_that_is_held_needs_no_answer() {
    let mut bench = Bench::shown(30, LIMITS);
    let out = bench.app.give(Event::Find(Target::Entry("e25".into())));
    assert_eq!(out.found, Some(Found::Here("e25".into())));
    let out = bench.app.give(Event::Find(Target::Message("m8".into())));
    assert_eq!(out.found, Some(Found::Here("e25".into())));
    assert!(bench.asked().is_empty());
    // What is held begins in the middle of this message.
    let out = bench.app.give(Event::Find(Target::Message("m6".into())));
    assert_eq!(out.found, None);
    assert_eq!(bench.answer().found, Some(Found::Here("e19".into())));
}

#[test]
fn rule_6_a_place_that_is_gone_or_cant_be_read_is_told_once() {
    let mut bench = Bench::shown(30, LIMITS);
    bench
        .app
        .give(Event::Find(Target::Message("nothing".into())));
    assert_eq!(bench.answer().found, Some(Found::Gone));
    for code in ["busy", "unsupported"] {
        bench.app.give(Event::Find(Target::Message("m1".into())));
        let out = bench.fails(refused(code));
        assert_eq!(out.found, Some(Found::Failed(refused(code))));
        assert!(bench.app.reads.is_empty(), "nothing is asked again");
        assert!(bench.app.follow.trouble().is_none());
    }
}

/* ---------------------------------------------------------- 7. another log */

/// Two screens, one at the chat's end and one in its middle.
fn at_two_places() -> Bench {
    let mut bench = Bench::shown(100, LIMITS);
    bench.app.give(Event::Find(Target::Entry("e41".into())));
    bench.answer();
    bench.app.give(Event::Shows(TWO, sees("e40", "e42")));
    bench.answers();
    assert_eq!(
        bench.drawn(),
        format!("{} - {}", names(26, 55), names(91, 100))
    );
    bench
}

#[test]
fn rule_7_the_old_list_stays_until_the_new_one_has_what_each_screen_shows() {
    let mut bench = at_two_places();
    let old = bench.drawn();
    bench.service.moves(0, true);
    bench.asked();
    bench.sign();
    assert_eq!(bench.drawn(), old);
    let out = bench.opens();
    assert!(!out.draw);
    assert_eq!(bench.drawn(), old);
    // e40 is the first entry of its message, whose others have new names.
    let around = Of::Around(Target::Message("m13".into()));
    assert_eq!(bench.asked(), [(Need::OnScreen, 10, around)]);
    let out = bench.answer();
    assert!(out.draw, "it takes the old one's place in one step");
    assert_eq!(out.found, None);
    let drawn = bench.drawn();
    assert!(
        drawn.starts_with("e35' e36 e37' e38 e39' e40 e41' e42 "),
        "{drawn}"
    );
    assert!(drawn.ends_with(" - e91' e92 e93' e94 e95' e96 e97' e98 e99' e100"));
    // The screens stand where they stood: what is asked next is near them.
    bench.answers();
    let of: Vec<Of> = bench.asked().into_iter().map(|(_, _, of)| of).collect();
    assert_eq!(of, [Of::From(bench.place("e45'"))]);
}

#[test]
fn rule_7_a_screen_that_shows_more_than_one_answer_waits_for_all_of_it() {
    let mut bench = Bench::shown(100, LIMITS);
    bench.app.give(Event::Find(Target::Entry("e41".into())));
    bench.answers();
    for last in ["e44", "e52"] {
        bench.app.give(Event::Shows(ONE, sees("e40", last)));
        bench.answers();
    }
    let old = bench.drawn();
    bench.service.moves(0, false);
    bench.sign();
    bench.opens();
    bench.answer();
    assert_eq!(bench.drawn(), old, "only the upper half is there");
    let out = bench.answer();
    assert!(out.draw);
    assert_ne!(bench.drawn(), old);
    assert!(bench.drawn().contains(&names(40, 52)));
}

#[test]
fn rule_7_a_screen_whose_top_isnt_in_the_new_log_goes_to_the_end() {
    let mut bench = at_two_places();
    for id in ["e40", "e41", "e42"] {
        bench.service.withdraws(id);
    }
    bench.service.moves(0, false);
    bench.sign();
    bench.opens();
    let out = bench.answer();
    assert!(out.draw);
    assert_eq!(bench.drawn(), names(91, 100));
    assert!(bench.app.reads.is_empty());
}

/// A runner that can't look for a message by its name says so each time.
#[test]
fn rule_7_a_place_that_cant_be_read_doesnt_keep_the_old_list() {
    let mut bench = at_two_places();
    bench.service.moves(0, false);
    bench.sign();
    bench.opens();
    let out = bench.fails(refused("unsupported"));
    assert!(out.draw);
    assert_eq!(bench.drawn(), names(91, 100));

    let mut bench = at_two_places();
    bench.service.moves(0, false);
    bench.sign();
    bench.opens();
    for tries in 1..=PATIENCE {
        assert!(bench.drawn().contains(" - "), "after {tries} tries");
        assert_eq!(bench.app.reads.len(), 1);
        bench.fails(refused("busy"));
        if tries < PATIENCE {
            bench.wakes();
        }
    }
    assert_eq!(bench.drawn(), names(91, 100));
}

/// What it names doesn't hold it: it goes along with the newest entries.
#[test]
fn rule_7_a_screen_at_the_end_goes_to_the_new_logs_end() {
    let mut bench = Bench::shown(100, LIMITS);
    let shows = || Event::Shows(ONE, sees_at_the_end("e97", "e99"));
    bench.app.give(shows());
    bench.service.moves(0, true);
    bench.sign();
    assert!(bench.opens().draw, "nothing is waited for");
    assert!(bench.drawn().ends_with(" e97' e98 e99' e100"));
    // Before the app has drawn the new list, it still names entries of the old.
    bench.app.give(shows());
    assert!(bench.asked().is_empty());
}

/// The entries it shows have the same names in the new log. So the app draws them
/// and has nothing new to say, but less is held above them there.
#[test]
fn rule_7_what_a_screen_at_the_end_has_named_counts_in_the_new_log() {
    let mut bench = Bench::shown(100, LIMITS);
    bench
        .app
        .give(Event::Shows(ONE, sees_at_the_end("e92", "e100")));
    bench.answers();
    bench.service.moves(0, false);
    bench.sign();
    bench.asked();
    assert!(bench.opens().draw);
    assert_eq!(bench.drawn(), names(91, 100));
    let before = Of::Before(bench.place("e91"));
    assert_eq!(bench.asked(), [(Need::Near, 10, before)]);
}

/// Coming back to a place while the new list is filled finds it as it was.
#[test]
fn rule_7_leaving_doesnt_change_the_list_over() {
    let mut bench = at_two_places();
    bench.app.give(Event::Leaves(ONE));
    let old = bench.drawn();
    bench.service.moves(0, false);
    bench.sign();
    bench.opens();
    bench.app.give(Event::Leaves(TWO));
    assert_eq!(bench.drawn(), old);
    bench.app.give(Event::Shows(TWO, sees("e40", "e42")));
    assert_eq!(bench.drawn(), old);
    bench.answers();
    assert!(bench.drawn().contains(&names(40, 42)));
}

/* ----------------------------------------------------------- 8. letting go */

#[test]
fn rule_8_the_farthest_stretch_goes_and_nothing_near_a_screen() {
    let limits = Limits { held: 60, ..LIMITS };
    let mut bench = Bench::shown(200, limits);
    // One screen stays in the middle, the other walks up from the end.
    bench.app.give(Event::Find(Target::Entry("e81".into())));
    bench.answers();
    bench.app.give(Event::Shows(TWO, sees("e80", "e82")));
    bench.answers();
    let mut top = 194;
    while top > 125 {
        top -= 3;
        let shows = sees(&format!("e{top}"), &format!("e{}", top + 4));
        bench.app.give(Event::Shows(ONE, shows));
        bench.answers();
        let shape = Shape::of(bench.app.follow.held(), true, limits);
        assert!(shape.entries <= limits.held + 10, "{}", shape.entries);
        let drawn = format!(" {} ", bench.drawn());
        for (first, last) in [(75, 87), (top - 5, top + 9), (191, 200)] {
            let last = last.min(200);
            let near = format!(" {} ", names(first, last));
            assert!(drawn.contains(&near), "{near} in {drawn}");
        }
    }
    assert!(!format!(" {} ", bench.drawn()).contains(" e160 "));
}

#[test]
fn rule_8_a_chat_that_nobody_looks_at_keeps_its_newest_entries() {
    let limits = Limits { held: 40, ..LIMITS };
    let mut bench = Bench::shown(30, limits);
    bench.app.give(Event::Leaves(ONE));
    for _ in 0..100 {
        let moment = bench.service.adds("passage", "settled");
        bench.tells(&moment);
        let shape = Shape::of(bench.app.follow.held(), true, limits);
        assert!(shape.entries <= limits.held);
    }
    assert!(bench.drawn().ends_with(&names(121, 130)));
}

/// A line at the end can have more entries under it than an app wants to hold.
#[test]
fn rule_8_what_a_screen_at_the_end_has_in_sight_stays() {
    let limits = Limits { held: 20, ..LIMITS };
    let mut bench = Bench::shown(100, limits);
    for first in ["e91", "e81"] {
        bench
            .app
            .give(Event::Shows(ONE, sees_at_the_end(first, "e100")));
        bench.answers();
    }
    assert_eq!(bench.drawn(), names(76, 100));
    let add = |bench: &mut Bench| {
        let moment = bench.service.adds("passage", "settled");
        bench.tells(&moment);
    };
    add(&mut bench);
    assert_eq!(bench.drawn(), names(76, 101));
    // Once it has left, only the newest entries matter there.
    bench.app.give(Event::Leaves(ONE));
    add(&mut bench);
    let shape = Shape::of(bench.app.follow.held(), true, limits);
    assert!(shape.entries <= limits.held, "{}", shape.entries);
    assert_eq!(bench.drawn(), names(93, 102));
}

/// The place a screen left stays, however much is held.
#[test]
fn rule_8_who_comes_back_finds_what_was_there() {
    let limits = Limits { held: 25, ..LIMITS };
    let mut bench = Bench::shown(200, limits);
    bench.app.give(Event::Find(Target::Entry("e81".into())));
    bench.answers();
    bench.app.give(Event::Shows(ONE, sees("e80", "e82")));
    bench.answers();
    bench.app.give(Event::Leaves(ONE));
    for _ in 0..40 {
        let moment = bench.service.adds("passage", "settled");
        bench.tells(&moment);
    }
    assert!(bench.drawn().contains(&names(75, 87)), "{}", bench.drawn());
}

/// An app that runs for days has many chats that nobody looks at. Such a chat
/// keeps its end and the place it was read at, and nothing while it's shown.
#[test]
fn rule_8_a_chat_that_rests_keeps_its_end_and_its_place() {
    let limits = Limits {
        held: 1_000,
        ..LIMITS
    };
    let mut bench = Bench::shown(200, limits);
    let mut top = 194;
    while top > 80 {
        top -= 3;
        let shows = sees(&format!("e{top}"), &format!("e{}", top + 4));
        bench.app.give(Event::Shows(ONE, shows));
        bench.answers();
    }
    let all = bench.drawn();
    bench.app.give(Event::Rests(30));
    assert_eq!(bench.drawn(), all, "a screen shows it");
    bench.app.give(Event::Leaves(ONE));
    bench.app.give(Event::Rests(30));
    let rests = bench.drawn();
    let shape = Shape::of(bench.app.follow.held(), true, limits);
    assert!(shape.entries <= 30, "{}: {rests}", shape.entries);
    assert!(rests.ends_with(&names(191, 200)), "{rests}");
    assert!(rests.contains(&names(top - 5, top + 9)), "{rests}");

    // The watch goes on, and who comes back reads what is missing.
    let moment = bench.service.adds("passage", "settled");
    bench.tells(&moment);
    assert!(bench.drawn().ends_with(&names(191, 201)));
    while top < 190 {
        top += 3;
        let shows = sees(&format!("e{top}"), &format!("e{}", top + 4));
        bench.app.give(Event::Shows(ONE, shows));
        bench.answers();
    }
    let drawn = format!(" {} ", bench.drawn());
    assert!(drawn.contains(&format!(" {} ", names(80, 201))), "{drawn}");
}

/// A screen's place counts from the moment it was named, also while there is no
/// watch and its first entry goes with the next answer.
#[test]
fn rule_8_a_screen_keeps_its_place_when_its_first_entry_goes() {
    let limits = Limits { held: 25, ..LIMITS };
    let mut bench = Bench::shown(60, limits);
    for first in ["e52", "e42"] {
        bench.app.give(Event::Shows(ONE, sees(first, "e55")));
        bench.answers();
    }
    bench.app.give(Event::Connection(false));
    bench.app.give(Event::Shows(ONE, sees("e39", "e50")));
    bench.service.withdraws("e39");
    for _ in 0..20 {
        bench.service.adds("passage", "settled");
    }
    bench.app.give(Event::Connection(true));
    bench.opens();
    bench.answers();
    assert!(bench.drawn().contains(&names(40, 50)), "{}", bench.drawn());
}

/* ----------------------------------------------------------- 9. refusals */

#[test]
fn rule_9_a_final_refusal_ends_everything() {
    let archived = Failure::Refused {
        code: "session_moved".into(),
        message: "no".into(),
        detail: Some(json!({ "archive": "a1" })),
    };
    let missing = refused("session_not_backed_up");
    let left = Failure::Refused {
        code: "session_unknown".into(),
        message: "no".into(),
        detail: Some(json!({ "cause": "session_left" })),
    };
    for failure in [refused("chat_not_readable"), missing, archived, left] {
        for by_a_read in [false, true] {
            let mut bench = Bench::shown(30, LIMITS);
            bench.app.give(Event::Shows(ONE, sees("e21", "e23")));
            let out = match by_a_read {
                true => bench.fails(failure.clone()),
                false => bench.ends(Err(failure.clone())),
            };
            assert!(out.draw && out.wake_at.is_none());
            assert_eq!(bench.app.follow.refused(), Some(&failure));
            assert!(bench.app.watch.is_none() && bench.app.reads.is_empty());
            assert_eq!(bench.drawn(), names(21, 30), "what is held stays");
            bench.app.give(Event::Connection(false));
            bench.app.give(Event::Connection(true));
            bench.app.give(Event::Shows(ONE, end(View::Full)));
            assert!(bench.app.watch.is_none());
            assert_eq!(bench.app.follow.refused(), Some(&failure));
        }
    }
    // The chat went to another computer, from which it may come back.
    let mut bench = Bench::shown(30, LIMITS);
    bench.ends(Err(refused("session_moved")));
    assert!(bench.app.follow.refused().is_none());
    // A new chat may be recorded a moment after it was opened.
    let mut bench = Bench::shown(30, LIMITS);
    bench.ends(Err(refused("session_unknown")));
    assert!(bench.app.follow.refused().is_none());
}

#[test]
fn rule_9_a_refused_chat_is_asked_again_when_a_screen_begins_to_show_it() {
    let failure = refused("chat_not_readable");
    for leaves in [false, true] {
        let mut bench = Bench::shown(30, LIMITS);
        for _ in 0..3 {
            bench.ends(Err(refused("busy")));
            bench.wakes();
        }
        bench.ends(Err(failure.clone()));
        let screen = match leaves {
            true => ONE,
            false => TWO,
        };
        if leaves {
            bench.app.give(Event::Leaves(ONE));
            assert_eq!(bench.app.follow.refused(), Some(&failure));
        }
        let out = bench.app.give(Event::Shows(screen, end(View::Full)));
        assert!(out.draw, "the app hears that the refusal is gone");
        assert!(bench.app.follow.refused().is_none());
        assert_eq!(bench.drawn(), names(21, 30), "what is held stays");
        let held = ("log 1".to_owned(), bench.service.n);
        assert_eq!(after(bench.watch()), Some(&held));
        bench.ends(Err(refused("busy")));
        assert_eq!(bench.wakes(), 1_000, "the pauses begin anew");
        bench.ends(Err(failure.clone()));
        assert_eq!(bench.app.follow.refused(), Some(&failure));
    }
}

#[test]
fn rule_9_who_looks_for_a_place_in_a_refused_chat_gets_an_answer() {
    let failure = refused("chat_not_readable");
    let failed = Some(Found::Failed(failure.clone()));
    let somewhere = || Event::Find(Target::Message("m1".into()));
    for by_a_read in [false, true] {
        let mut bench = Bench::shown(30, LIMITS);
        bench.app.give(somewhere());
        let out = match by_a_read {
            true => bench.fails(failure.clone()),
            false => bench.ends(Err(failure.clone())),
        };
        assert_eq!(out.found, failed, "it is refused meanwhile");
        assert_eq!(bench.app.give(somewhere()).found, failed);
        // Each was answered, so nobody looks for it when the chat is back.
        bench.app.give(Event::Shows(TWO, end(View::Full)));
        bench.opens();
        assert!(bench.app.reads.is_empty());
    }
}

#[test]
fn rule_9_a_watch_that_fails_is_asked_again_after_growing_pauses() {
    let mut bench = Bench::shown(5, LIMITS);
    let mut waits = Vec::new();
    for at in 0..8 {
        let out = bench.ends(Err(refused("busy")));
        let trouble = bench.app.follow.trouble();
        assert_eq!(trouble.is_some(), at > 0, "not in the first pause");
        assert_eq!(out.draw, at == 1, "the app hears when it changes");
        waits.push(bench.wakes() / 1_000);
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
    // An opening alone doesn't start the pauses over, but it's no trouble.
    assert!(bench.opens().draw);
    assert!(bench.app.follow.trouble().is_none());
    bench.ends(Ok(()));
    assert_eq!(bench.wakes(), 60_000);
    // A second notice does, and so do ten seconds.
    bench.opens();
    bench.sign();
    bench.ends(Ok(()));
    assert_eq!(bench.wakes(), 1_000);
    bench.opens();
    bench.app.now += 9_999;
    bench.ends(Ok(()));
    assert_eq!(bench.wakes(), 2_000);
    bench.opens();
    bench.app.now += 10_000;
    bench.ends(Ok(()));
    assert_eq!(bench.wakes(), 1_000);
}

#[test]
fn rule_9_who_opens_a_chat_waits_out_no_pause() {
    let mut bench = Bench::shown(5, LIMITS);
    for _ in 0..4 {
        bench.ends(Err(refused("busy")));
        bench.wakes();
    }
    bench.app.give(Event::Leaves(ONE));
    bench.ends(Err(refused("busy")));
    assert!(bench.app.watch.is_none(), "it waits sixteen seconds");
    bench.app.give(Event::Shows(ONE, end(View::Full)));
    assert!(bench.app.watch.is_some());
    // Opening it often doesn't make the pauses short again.
    bench.ends(Err(refused("busy")));
    assert!(bench.app.watch.is_none());
    bench.app.give(Event::Shows(ONE, end(View::Full)));
    assert!(bench.app.watch.is_none(), "scrolling doesn't ask sooner");
    assert_eq!(bench.wakes(), 32_000);
}

#[test]
fn rule_9_a_read_that_fails_is_asked_again_after_growing_pauses() {
    let mut bench = Bench::shown(60, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e51", "e53")));
    for seconds in [1, 2, 4] {
        bench.fails(Failure::RouteDead);
        assert_eq!(bench.app.follow.trouble().is_some(), seconds > 1);
        assert!(bench.app.reads.is_empty());
        bench.app.give(Event::Shows(ONE, sees("e52", "e54")));
        assert!(bench.app.reads.is_empty(), "scrolling doesn't ask sooner");
        assert_eq!(bench.wakes(), seconds * 1_000);
        assert_eq!(bench.app.reads.len(), 1);
    }
    bench.answer();
    assert_eq!(bench.drawn(), names(41, 60));
    assert!(bench.app.follow.trouble().is_none());
}

/// An answer that doesn't help, or can't be read, would otherwise be asked for
/// again at once, for ever.
#[test]
fn rule_9_a_useless_answer_is_a_failure() {
    let nothing = json!({ "log": "log 1", "asOf": 1 }).to_string();
    for body in [nothing.as_str(), "", "[1]", r#"{"log":7}"#] {
        let mut bench = Bench::shown(60, LIMITS);
        bench.app.give(Event::Shows(ONE, sees("e51", "e53")));
        for seconds in [1, 2, 4] {
            let id = bench.app.reads[0].id;
            bench.app.give(Event::Answer(id, Ok(body.into())));
            assert!(bench.app.reads.is_empty(), "{body}");
            assert_eq!(bench.wakes(), seconds * 1_000);
        }
    }
    let mut bench = Bench::shown(5, LIMITS);
    let id = bench.watch().id;
    let out = bench.app.give(Event::Notice(id, b"?".into()));
    assert_eq!(out.drop, [id]);
    assert_eq!(bench.wakes(), 1_000);
}

#[test]
fn rule_9_a_read_without_an_answer_is_given_up() {
    let mut bench = Bench::shown(60, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e51", "e53")));
    let id = bench.app.reads[0].id;
    // The watch still speaks, so only the read is to blame.
    for _ in 0..8 {
        bench.app.now += 20_000;
        bench.sign();
    }
    assert_eq!(bench.wakes(), 20_000);
    assert!(bench.app.reads.is_empty());
    assert_eq!(bench.wakes(), 1_000);
    assert_ne!(bench.app.reads[0].id, id);
}

/* ------------------------------------------------ 10. without a connection */

#[test]
fn rule_10_without_a_connection_nothing_is_asked_and_nothing_failed() {
    let mut bench = Bench::shown(60, LIMITS);
    for _ in 0..4 {
        bench.ends(Err(Failure::RouteDead));
        bench.wakes();
    }
    bench.opens();
    bench.app.give(Event::Shows(ONE, sees("e51", "e53")));
    let (watch, read) = (bench.watch().id, bench.app.reads[0].id);
    bench.fails(Failure::RouteDead);
    bench.wakes();
    let again = bench.app.reads[0].id;
    let out = bench.app.give(Event::Connection(false));
    assert_eq!(out.drop, [watch, again]);
    assert_eq!((out.asks.len(), out.wake_at), (0, None));
    for id in [read, again] {
        bench.app.give(Event::Answer(id, Err(Failure::RouteDead)));
    }
    bench.app.give(Event::Ended(watch, Err(Failure::RouteDead)));
    bench.app.give(Event::Shows(ONE, sees("e52", "e54")));
    assert!(bench.app.follow.trouble().is_none());
    assert_eq!(bench.drawn(), names(51, 60));

    bench.app.give(Event::Connection(true));
    bench.opens();
    bench.answer();
    assert_eq!(bench.drawn(), names(41, 60));
    bench.ends(Err(refused("busy")));
    assert_eq!(bench.wakes(), 1_000, "the pauses begin anew");
}

/* -------------------------------------------------------------- the costs */

/// How often everything held was sorted, and how many entries were looked at.
fn work_of(does: impl FnOnce()) -> (usize, usize) {
    work::RUNS.set(0);
    work::ENTRIES.set(0);
    does();
    (work::RUNS.get(), work::ENTRIES.get())
}

/// A chat that is held whole, with a screen in its middle and one at its end.
fn held_whole(entries: u64) -> Bench {
    let limits = Limits {
        read: 200,
        held: 10_000,
        ..LIMITS
    };
    let mut bench = Bench::shown(entries, limits);
    while bench.app.follow.held().runs(View::Full)[0]
        .stretch
        .from
        .is_some()
    {
        let first = bench.app.follow.held().runs(View::Full)[0].entries[0];
        let sees = sees(&first.id, &first.id);
        bench.app.give(Event::Shows(ONE, sees));
        bench.answers();
    }
    let middle = format!("e{}", entries / 2);
    bench.app.give(Event::Shows(ONE, sees(&middle, &middle)));
    bench.app.give(Event::Shows(TWO, end(View::Full)));
    assert_eq!(bench.drawn(), names(1, entries));
    bench
}

#[test]
fn a_word_costs_the_same_in_a_chat_of_any_length() {
    let work = [300, 3_000].map(|entries| {
        let mut bench = held_whole(entries);
        work_of(|| {
            let moment = bench.service.writes(&format!("e{entries}"), " more");
            assert!(bench.tells(&moment).draw);
        })
    });
    assert_eq!(work, [(0, 0); 2], "nothing moved, so nothing is looked at");
}

#[test]
fn a_scroll_step_and_a_sign_of_life_sort_nothing() {
    let mut bench = held_whole(3_000);
    for at in 1_000..1_200 {
        let work = work_of(|| {
            let shows = sees(&format!("e{at}"), &format!("e{}", at + 20));
            let out = bench.app.give(Event::Shows(ONE, shows));
            assert!(out.asks.is_empty() && out.drop.is_empty() && !out.draw);
        });
        assert_eq!(work, (0, 0));
    }
    let work = work_of(|| assert!(!bench.sign().draw));
    assert_eq!(work, (0, 0));

    // Neither does one that comes near an edge while the answer is on its way.
    let mut bench = Bench::shown(100, LIMITS);
    bench.app.give(Event::Shows(ONE, sees("e92", "e94")));
    let work = work_of(|| {
        bench.app.give(Event::Shows(ONE, sees("e91", "e93")));
    });
    assert_eq!(work, (0, 0));
}

/* --------------------------------------------------------------- recorded */

#[test]
fn a_recorded_chat_ends_with_its_screen() {
    let chats = [
        fixture!("chat-list-played-draft-6/anthropic.json"),
        fixture!("chat-list-played-draft-6/antigravity.json"),
        fixture!("chat-list-played-draft-6/claude-code.json"),
        fixture!("chat-list-played-draft-6/gemini.json"),
        fixture!("chat-list-played-draft-6/openai-chat.json"),
        fixture!("chat-list-played-draft-6/openai-responses-no-summary.json"),
        fixture!("chat-list-played-draft-6/openai-responses.json"),
        fixture!("chat-list-played-draft-6/opencode2.json"),
        fixture!("chat-list-played-draft-6/pi.json"),
    ];
    for chat in chats {
        let chat: Value = serde_json::from_str(chat).unwrap();
        let mut app = App::new(None, LIMITS);
        app.give(Event::Shows(ONE, end(View::Full)));
        app.give(Event::Watch(true));
        let id = app.watch.as_ref().unwrap().id;
        let notices = chat["notices"].as_array().unwrap();
        for notice in [&chat["opened"]].into_iter().chain(notices) {
            assert!(app.give(Event::Notice(id, bytes(notice))).draw);
        }
        let runs = app.follow.held().runs(View::Full);
        assert_eq!(runs.len(), 1);
        let screen: Vec<Entry> = serde_json::from_value(chat["screen"].clone()).unwrap();
        let drawn: Vec<Entry> = runs[0].entries.iter().copied().cloned().collect();
        assert_eq!(drawn, screen);
        assert!(app.reads.is_empty());
        assert_eq!(app.watch.unwrap().id, id, "nothing was missing");
    }
}

/// Also when Chat Views can't reach the runner, the watch stands and says so.
#[test]
fn what_the_chat_says_of_itself_is_no_failure() {
    let states = fixture!("chat-list-draft-11/chat-states.json");
    let states: Map<String, Value> = serde_json::from_str(states).unwrap();
    let mut bench = Bench::shown(5, LIMITS);
    let id = bench.watch().id;
    let mut contents: Vec<Value> = states.into_iter().map(|(_, content)| content).collect();
    contents.push(json!({ "trouble": "runner_unreachable" }));
    contents.push(json!({ "trouble": "chat_not_readable" }));
    for content in contents {
        let n = bench.told;
        let notice = json!({
            "log": "log 1", "asOf": n + 1, "after": n,
            "entries": [{
                "id": "chat", "rev": n + 1, "kind": "chat", "place": "~~", "content": content,
            }],
        });
        bench.told += 1;
        let out = bench.app.give(Event::Notice(id, bytes(&notice)));
        assert!(out.draw && out.drop.is_empty() && out.asks.is_empty());
        assert!(bench.app.follow.trouble().is_none());
        assert!(bench.app.follow.refused().is_none());
        let chat = bench.app.follow.held().chat().unwrap();
        assert_eq!(Value::from(chat.content.clone()), content);
    }
}

/// While the runner is off, each attempt gets one answer and then the refusal.
/// The app's line about the refusal stands still through all of them.
#[test]
fn a_recorded_answer_before_a_refusal_ends_no_trouble() {
    let recorded = fixture!("chat-list-runner-away-v1/runner-away.json");
    let recorded: Value = serde_json::from_str(recorded).unwrap();
    let mut app = App::new(None, LIMITS);
    app.give(Event::Shows(ONE, end(View::Full)));
    app.give(Event::Watch(true));
    let id = app.watch.as_ref().unwrap().id;
    for step in ["opened", "runnerOff"] {
        for answer in recorded[step].as_array().unwrap() {
            app.give(Event::Notice(id, bytes(answer)));
        }
    }
    app.give(Event::Connection(false));
    app.give(Event::Connection(true));
    let refusal: Failure = Failure::Refused {
        code: recorded["thenRefused"][0]["code"].as_str().unwrap().into(),
        message: "no".into(),
        detail: Some(recorded["thenRefused"][0]["detail"].clone()),
    };
    let mut answer = recorded["openedAgain"][0].clone();
    for attempt in 0..5 {
        let id = app.watch.as_ref().unwrap().id;
        app.give(Event::Notice(id, bytes(&answer)));
        let told = (attempt > 1).then_some(&refusal);
        assert_eq!(app.follow.trouble(), told, "attempt {attempt}");
        app.give(Event::Ended(id, Err(refusal.clone())));
        app.now += 60_000;
        app.give(Event::Tick);
        // The next one goes on from here, with nothing new.
        answer["after"] = answer["asOf"].clone();
    }
    let id = app.watch.as_ref().unwrap().id;
    app.give(Event::Notice(id, bytes(&recorded["runnerBack"][0])));
    assert_eq!(app.follow.trouble(), None);
}

#[test]
fn a_recorded_chat_with_every_kind_of_entry_is_held_as_it_came() {
    for (chat, view) in [
        (fixture!("chat-list-draft-11/every-kind.json"), View::Full),
        (fixture!("chat-list-draft-11/plain-text.json"), View::Full),
        (
            fixture!("chat-list-draft-11/every-kind-simple.json"),
            View::Simple,
        ),
    ] {
        let mut app = App::new(None, LIMITS);
        app.give(Event::Shows(ONE, end(view)));
        app.give(Event::Watch(true));
        let id = app.watch.as_ref().unwrap().id;
        app.give(Event::Notice(id, chat.into()));
        let answer = calls::answer(chat.as_bytes()).unwrap();
        let entries = answer.entries.iter();
        let mut entries: Vec<&Entry> = entries.filter(|entry| entry.id != "chat").collect();
        entries.sort_by_key(|entry| &entry.place);
        let runs = app.follow.held().runs(view);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].entries, entries);
        assert!(app.reads.is_empty());
        for entry in entries {
            let Some(message) = &entry.message else {
                continue;
            };
            let out = app.give(Event::Find(Target::Message(message.clone())));
            let Some(Found::Here(id)) = out.found else {
                panic!("{message} is there: {:?}", out.found);
            };
            let found = app.follow.held().entry(&id).unwrap();
            assert_eq!(found.message.as_ref(), Some(message));
        }
    }
}

/// Whatever a service sends, the app goes on, and doesn't ask without end.
#[test]
fn nonsense_never_ends_the_app() {
    use super::service::Dice;
    let places = ["", "a", "e", "00000100", "00000950", "~", "~~", "ü"];
    for seed in 1..400 {
        let mut dice = Dice::new(seed);
        let limits = Limits {
            read: dice.below(4) as u32,
            ahead: dice.below(4),
            held: dice.below(20),
        };
        let mut bench = Bench::new(100, limits);
        bench.app.give(Event::Shows(ONE, end(View::Full)));
        bench.app.give(Event::Watch(true));
        for _ in 0..60 {
            let place = |dice: &mut Dice| places[dice.below(places.len())];
            let mut stretch = json!({});
            for side in ["from", "before"] {
                if !dice.once_in(3) {
                    stretch[side] = place(&mut dice).into();
                }
            }
            let entries: Vec<Value> = (0..dice.below(6))
                .map(|_| {
                    json!({
                        "id": place(&mut dice), "rev": dice.below(9), "place": place(&mut dice),
                        "kind": (["passage", "chat", "new"][dice.below(3)]), "simple": dice.once_in(2),
                    })
                })
                .collect();
            let answer = json!({
                "log": (["a", "b"][usize::from(dice.once_in(9))]), "asOf": dice.below(4),
                "after": dice.below(4), "view": (["full", "simple"][dice.below(2)]),
                "stretches": [stretch], "entries": entries, "neverSeen": [place(&mut dice)],
                "growth": [{ "id": place(&mut dice), "rev": dice.below(9), "onto": dice.below(9), "text": "x" }],
            });
            let event = match dice.below(4) {
                0 => {
                    let between = Some((place(&mut dice).into(), place(&mut dice).into()));
                    let view = [View::Full, View::Simple][dice.below(2)];
                    let at_end = dice.once_in(2);
                    Event::Shows(
                        ONE,
                        Sees {
                            view,
                            at_end,
                            between,
                        },
                    )
                }
                1 if !bench.app.reads.is_empty() => {
                    Event::Answer(bench.app.reads[0].id, Ok(bytes(&answer)))
                }
                2 => Event::Find(Target::Message(place(&mut dice).into())),
                _ => match &bench.app.watch {
                    Some(watch) => Event::Notice(watch.id, bytes(&answer)),
                    None => Event::Tick,
                },
            };
            let asks = bench.app.give(event).asks.len();
            assert!(asks < 10);
            if bench.app.watch.is_none() {
                bench.wakes();
            }
        }
    }
}
