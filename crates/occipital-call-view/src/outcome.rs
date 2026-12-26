//! How a call stands, in a word or two and the colour they are written in.

use std::borrow::Cow;

use serde::Serialize;

use crate::Call;

/// The colour of a quiet, cautionary, negative or positive call outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Muted,
    Warning,
    Danger,
    Success,
}

/// The row sometimes carries a more specific outcome, such as change totals.
/// When it doesn't, the call's own facts determine these words and their tone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub label: Cow<'static, str>,
    pub tone: Tone,
    pub running: bool,
}

/// What a transcript records of how a call ended, by which [`outcome`] words
/// it. A status and a reason can be words that nobody here knows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ended<'a> {
    pub status: Option<&'a str>,
    pub is_error: Option<bool>,
    /// Why the call ended without an answer.
    pub unanswered: Option<&'a str>,
    pub finished_at_ms: Option<u64>,
}

/// How a call stands. `runs` is what the chat's list says of its entry. What a
/// transcript holds can't tell a call that runs from one whose end nobody
/// recorded.
pub fn outcome(ended: Ended<'_>, runs: bool) -> Option<Outcome> {
    if runs {
        return Some(Outcome {
            label: "Running".into(),
            tone: Tone::Muted,
            running: true,
        });
    }
    let (label, tone): (Cow<'static, str>, Tone) = match (
        ended.status,
        ended.unanswered,
        ended.is_error,
        ended.finished_at_ms,
    ) {
        (Some("refused" | "denied"), _, _, _) | (_, Some("denied" | "refused"), _, _) => {
            ("Refused".into(), Tone::Danger)
        }
        // An error can stand beside the reason, for the model to read.
        (_, Some(why), _, _) => (unanswered_words(why).into(), Tone::Muted),
        (Some("error" | "failed"), _, _, _) | (_, _, Some(true), _) => {
            ("Failed".into(), Tone::Danger)
        }
        (Some("completed"), _, _, _) | (_, _, _, Some(_)) => ("Done".into(), Tone::Muted),
        _ => return None,
    };
    Some(Outcome {
        label,
        tone,
        running: false,
    })
}

/// Why a call has no answer, in words, from the reason its runner gives. A
/// stop is one word however it came: a runner can say `interrupted` while the
/// call is live and `cancelled` once it is stored.
pub fn unanswered_words(why: &str) -> String {
    match why {
        "cancelled" | "interrupted" => "Stopped".into(),
        "denied" | "refused" => "Refused".into(),
        "not_executed" => "Not run".into(),
        "" => "No answer".into(),
        other => {
            let mut words = other.replace('_', " ");
            if let Some(first) = words.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            words
        }
    }
}

impl Call<'_> {
    pub(crate) fn outcome(&self) -> Option<Outcome> {
        outcome(self.ended(), self.runs)
    }

    fn ended(&self) -> Ended<'_> {
        Ended {
            status: self.status,
            is_error: self.is_error,
            unanswered: self.unanswered,
            finished_at_ms: self.finished_at_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_of_an_end_supplies_the_words_and_their_tone() {
        for (ended, words, tone) in [
            (
                Ended {
                    status: Some("error"),
                    finished_at_ms: Some(2590),
                    ..Ended::default()
                },
                "Failed",
                Tone::Danger,
            ),
            (
                Ended {
                    unanswered: Some("denied"),
                    ..Ended::default()
                },
                "Refused",
                Tone::Danger,
            ),
            (
                Ended {
                    status: Some("completed"),
                    ..Ended::default()
                },
                "Done",
                Tone::Muted,
            ),
            // A stored call that the person stopped carries an error for the
            // model beside its reason. It was stopped and didn't fail.
            (
                Ended {
                    status: Some("error"),
                    is_error: Some(true),
                    unanswered: Some("cancelled"),
                    finished_at_ms: None,
                },
                "Stopped",
                Tone::Muted,
            ),
            // A reason from a later runner reads as it was sent.
            (
                Ended {
                    unanswered: Some("station_closed"),
                    ..Ended::default()
                },
                "Station closed",
                Tone::Muted,
            ),
        ] {
            let said = outcome(ended, false).unwrap();
            assert_eq!((said.label.as_ref(), said.tone), (words, tone), "{ended:?}");
        }
        // A record can say that its call runs, but only the list decides.
        let running = Ended {
            status: Some("running"),
            ..Ended::default()
        };
        assert_eq!(outcome(running, true).unwrap().label, "Running");
        assert_eq!(outcome(running, false), None);
    }
}
