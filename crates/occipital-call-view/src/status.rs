//! A call on the archive, a program, the web or a screen: its input, and how
//! it stands above and below what it did.

use serde_json::Value;

use crate::{
    Call, Text,
    fields::{fields, output},
    object::Object,
    outcome::{Outcome, Tone},
    view::{Fact, Fold, Format, Head, Icon, Part, StateKind, View},
    words::{line_count, running_since},
};
pub(crate) use crate::{
    fields::{field as row, table},
    words::{count, number, word},
};

pub(crate) struct Input<'a>(Object<'a>);

impl<'a> Input<'a> {
    pub(crate) fn read(call: &Call<'a>) -> Option<Self> {
        if call.input.shortened {
            return None;
        }
        Self::preview(call)
    }

    /// Read fields even when their values may be shortened by the transcript page.
    pub(crate) fn preview(call: &Call<'a>) -> Option<Self> {
        Object::read(call.input.as_deref()?).map(Self)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub(crate) fn word(&self, key: &str) -> Option<&str> {
        word(self.get(key)?)
    }

    pub(crate) fn facts(&self, parts: &mut Vec<Part>, labels: &[(&str, &str)]) {
        parts.extend(table(fields(self.0.iter(), labels, &[]), None));
    }
}

fn result<'a>(call: &Call<'a>) -> Option<&'a Text> {
    call.output
        .text
        .as_ref()
        .filter(|text| !text.is_empty() || call.media.is_empty())
}

/// `part` of the call's result as a range of it.
pub(crate) fn shared(call: &Call<'_>, part: &str) -> Text {
    result(call).map_or_else(|| part.into(), |text| text.share(part))
}

pub(crate) fn label(text: impl Into<String>, tone: Tone, running: bool) -> Outcome {
    Outcome {
        label: text.into().into(),
        tone,
        running,
    }
}

pub(crate) struct Status {
    pub(crate) outcome: Option<Outcome>,
    pub(crate) first: Option<Part>,
    pub(crate) last: Option<Part>,
}

impl Status {
    pub(crate) fn of(call: &Call<'_>) -> Self {
        let outcome = call.outcome();
        // A returned file is an answer even when it has no text beside it.
        let no_result = result(call).is_none() && call.media.is_empty();
        let mut status = Self {
            outcome,
            first: None,
            last: None,
        };
        if let Some(outcome) = &status.outcome {
            if outcome.tone == Tone::Danger {
                status.first = Some(Part::state(
                    StateKind::Failed,
                    result(call).map_or_else(|| outcome.label.as_ref().into(), Text::clone),
                    None,
                ));
            } else if outcome.running {
                let words = running_since(call.started_at_ms, call.now, call.zone);
                status.last = Some(Part::state(StateKind::Running, words, None));
            } else if no_result {
                status.last = Some(Part::state(
                    StateKind::Info,
                    "No output is held for this call.",
                    None,
                ));
            }
        }
        status
    }

    pub(crate) fn fail(&mut self, words: Text) {
        self.outcome = Some(label("Failed", Tone::Danger, false));
        self.first = Some(Part::state(StateKind::Failed, words, None));
        self.last = None;
    }

    pub(crate) fn success(&self) -> bool {
        self.first.is_none() && !self.outcome.as_ref().is_some_and(|s| s.running)
    }

    /// The result of a call that succeeded, when all of it is held.
    pub(crate) fn text<'a>(&self, call: &Call<'a>) -> Option<&'a str> {
        let whole = self.success() && !call.output.cut_short();
        whole.then(|| result(call)).flatten().map(Text::as_str)
    }

    pub(crate) fn finish(
        self,
        icon: Icon,
        title: impl Into<String>,
        beside: Option<String>,
        mut parts: Vec<Part>,
    ) -> View {
        parts.splice(..0, self.first);
        parts.extend(self.last);
        View {
            head: Some(Head {
                icon,
                title: title.into(),
                beside,
                outcome: self.outcome,
            }),
            parts,
            action: None,
        }
    }
}

pub(crate) fn caption(label: &str, facts: Vec<String>, copies: Option<Text>) -> Part {
    Part::Caption {
        label: label.into(),
        facts,
        copies,
    }
}

pub(crate) fn literal(parts: &mut Vec<Part>, label: &str, text: Text) {
    let lines = vec![line_count(&text)];
    output(
        parts,
        label.into(),
        text,
        Format::Literal,
        Fold::OUTPUT,
        lines,
    );
}

pub(crate) fn as_written(parts: &mut Vec<Part>, status: &Status, call: &Call<'_>) {
    if status.success()
        && let Some(text) = result(call)
    {
        literal(parts, "Output", text.clone());
    }
}

pub(crate) fn fact(icon: Option<Icon>, text: impl Into<String>) -> Fact {
    Fact {
        icon,
        label: None,
        text: text.into(),
        copies: None,
    }
}
