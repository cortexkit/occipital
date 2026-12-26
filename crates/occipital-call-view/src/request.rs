//! A call on files, code or a background command, read once for its builder.

use crate::{
    Call, Text, Zone,
    commands::display_folder,
    fields::{fields, output},
    object::Object,
    outcome::{Outcome, Tone},
    view::{Fact, Fold, Format, Head, HintStyle, Icon, Part, StateKind, TableRow, View},
    words::{line_count, number, running_since, word},
};

pub(crate) struct Request<'a> {
    pub input: Object<'a>,
    text: Option<&'a Text>,
    ended: Option<Outcome>,
    start: Option<u64>,
    now: u64,
    zone: Zone,
}

impl<'a> Request<'a> {
    pub fn of(call: &Call<'a>) -> Option<Self> {
        if call.input.shortened {
            return None;
        }
        let input = Object::read(call.input.as_deref()?)?;
        Some(Self {
            input,
            text: call.output.text.as_ref(),
            ended: call.outcome(),
            start: call.started_at_ms,
            now: call.now,
            zone: call.zone,
        })
    }

    pub fn word(&self, key: &str) -> Option<&str> {
        word(self.input.get(key)?)
    }

    pub fn uint(&self, key: &str) -> Option<u64> {
        self.input.get(key)?.as_u64()
    }

    pub fn answer(&self) -> Option<&'a str> {
        (!self.failed())
            .then_some(self.text)
            .flatten()
            .map(Text::as_str)
    }

    /// `part` of the call's result as a range of it.
    pub fn shared(&self, part: &str) -> Text {
        self.text
            .map_or_else(|| part.into(), |text| text.share(part))
    }

    pub fn failed(&self) -> bool {
        self.ended
            .as_ref()
            .is_some_and(|ended| ended.tone == Tone::Danger)
    }

    pub fn view(&self, icon: Icon, title: impl Into<String>, beside: Option<String>) -> View {
        let mut view = View {
            head: Some(Head {
                icon,
                title: self
                    .word("description")
                    .or_else(|| self.word("title"))
                    .map_or_else(|| title.into(), str::to_owned),
                beside,
                outcome: self.ended.clone(),
            }),
            ..View::default()
        };
        if let Some(ended) = &self.ended {
            if self.failed() {
                view.parts.push(Part::state(
                    StateKind::Failed,
                    self.text
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| ended.label.as_ref().into(), Text::clone),
                    None,
                ));
            } else if ended.running && self.text.is_none() {
                let words = running_since(self.start, self.now, self.zone);
                view.parts
                    .push(Part::state(StateKind::Running, words, None));
            }
        }
        view
    }

    pub fn table(&self, labels: &[(&str, &str)], skip: &[&str]) -> Vec<TableRow> {
        fields(self.input.iter(), labels, skip)
    }

    pub fn extra(&self, view: &mut View, labels: &[(&str, &str)], shown: &[&str]) {
        view.table(self.table(labels, shown));
    }

    pub fn written(&self, view: &mut View) {
        if let Some(text) = self.answer() {
            output(
                &mut view.parts,
                "OUTPUT".into(),
                self.shared(text),
                Format::Literal,
                Fold::OUTPUT,
                vec![line_count(text)],
            );
        }
    }
}

pub(crate) fn fact(icon: Option<Icon>, label: Option<&str>, text: impl Into<String>) -> Fact {
    Fact {
        icon,
        label: label.map(str::to_owned),
        text: text.into(),
        copies: None,
    }
}

pub(crate) fn caption(label: &str, facts: Vec<String>, text: Option<Text>) -> Part {
    Part::Caption {
        label: label.into(),
        facts,
        copies: text,
    }
}

pub(crate) fn hint(text: impl Into<Text>) -> Part {
    Part::Hint {
        text: text.into(),
        style: HintStyle::Quiet,
    }
}

pub(crate) fn title_outcome(view: &mut View, label: impl Into<String>, running: bool) {
    if let Some(head) = &mut view.head {
        head.outcome = Some(Outcome {
            label: label.into().into(),
            tone: Tone::Muted,
            running,
        });
    }
}

pub(crate) fn filename(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

pub(crate) fn folder(path: &str) -> Option<String> {
    let (parent, _) = path.rsplit_once(['/', '\\'])?;
    Some(if parent.is_empty() {
        "/".into()
    } else {
        display_folder(parent)
    })
}

pub(crate) fn numbered(line: &str) -> Option<(u64, &str)> {
    let (number_text, text) = line.split_once(": ")?;
    let n = number(number_text.trim_start_matches(' '))?;
    (n != 0).then_some((n, text))
}
