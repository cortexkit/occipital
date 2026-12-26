//! A call of the module that runs the Fonsos (Prefrontal), read once for its
//! builder: what was asked, what the module's record says, and its reply.

use serde_json::Value;

use crate::{
    Call, Text, Zone,
    fields::{fields, output, table},
    object::Object,
    outcome::{Outcome, Tone},
    view::{Fact, Fold, Format, Head, Icon, Part, Party, Row, StateKind, View},
    words::{is_agent_id, is_id, running_since, word},
};

pub(crate) struct Held<'a> {
    pub(crate) input: Object<'a>,
    stored: [Option<&'a Value>; 3],
    reply: Option<&'a Text>,
    shortened: bool,
    status: Option<Outcome>,
    start: Option<u64>,
    now: u64,
    zone: Zone,
    name_of: &'a dyn Fn(&str) -> Option<String>,
}

impl<'a> Held<'a> {
    pub(crate) fn new(call: &Call<'a>) -> Option<Self> {
        // Even valid JSON can be a preview missing a discriminator or a field.
        if call.input.shortened {
            return None;
        }
        let input = Object::read(call.input.as_deref()?)?;
        let reply = call.output.text.as_ref();
        let status = call.outcome();
        if reply.is_none()
            && status
                .as_ref()
                .is_some_and(|s| !s.running && s.tone != Tone::Danger)
        {
            return None;
        }
        Some(Self {
            input,
            stored: [call.completion, call.detail, call.record],
            reply,
            shortened: call.output.cut_short(),
            status,
            start: call.started_at_ms,
            now: call.now,
            zone: call.zone,
            name_of: call.name_of,
        })
    }

    pub(crate) fn word(&self, key: &str) -> Option<&str> {
        word(self.input.get(key)?)
    }

    pub(crate) fn record(&self, key: &str) -> Option<&'a str> {
        self.stored.iter().flatten().find_map(|v| word(v.get(key)?))
    }

    pub(crate) fn number(&self, key: &str) -> Option<u64> {
        self.stored
            .iter()
            .flatten()
            .find_map(|v| v.get(key)?.as_u64())
    }

    pub(crate) fn row_id(&self, key: &str, prefix: &str) -> Option<&'a str> {
        self.record(key).filter(|value| is_id(value, prefix))
    }

    pub(crate) fn title<'b>(&'b self, fallback: &'b str) -> &'b str {
        self.word("description")
            .or_else(|| self.word("title"))
            .unwrap_or(fallback)
    }

    pub(crate) fn failed(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.tone == Tone::Danger)
    }

    pub(crate) fn running(&self) -> bool {
        !self.failed() && (self.reply.is_none() || self.status.as_ref().is_some_and(|s| s.running))
    }

    pub(crate) fn known_reply(&self) -> Option<&'a str> {
        self.reply
            .filter(|_| !self.failed() && !self.running() && !self.shortened)
            .map(Text::as_str)
    }

    /// The whole reply, whatever it says.
    pub(crate) fn reply(&self) -> Option<&'a str> {
        self.reply.map(Text::as_str)
    }

    /// `part` of the reply as a range of it.
    pub(crate) fn shared(&self, part: &str) -> Text {
        self.reply
            .map_or_else(|| part.into(), |reply| reply.share(part))
    }

    /// The Fonso that a call names by `value`, which can be its name or its
    /// id. A page says the name the app shows for an id, and the id itself
    /// only for a Fonso the app doesn't know.
    pub(crate) fn party(&self, value: &str) -> Party {
        let known = (self.name_of)(value);
        let agent = (known.is_some() || is_agent_id(value)).then(|| value.to_owned());
        Party {
            name: known.unwrap_or_else(|| value.to_owned()),
            agent,
        }
    }

    pub(crate) fn begin(
        &self,
        icon: Icon,
        title: &str,
        beside: Option<String>,
        success: Option<String>,
    ) -> View {
        let mut parts = Vec::new();
        let outcome = if self.failed() {
            let words = self.reply.filter(|text| !text.trim().is_empty());
            parts.push(state(
                StateKind::Failed,
                words.map_or_else(
                    || "The call did not finish successfully.".into(),
                    Text::clone,
                ),
            ));
            self.status.clone()
        } else if self.running() {
            let words = running_since(self.start, self.now, self.zone);
            parts.push(state(StateKind::Running, words));
            Some(Outcome {
                label: "Running".into(),
                tone: Tone::Muted,
                running: true,
            })
        } else {
            success
                .map(|label| Outcome {
                    label: label.into(),
                    tone: Tone::Muted,
                    running: false,
                })
                .or_else(|| self.status.clone())
        };
        View {
            head: Some(Head {
                icon,
                title: title.into(),
                beside,
                outcome,
            }),
            action: None,
            parts,
        }
    }

    pub(crate) fn extra(&self, parts: &mut Vec<Part>, shown: &[&str], labels: &[(&str, &str)]) {
        parts.extend(table(fields(self.input.iter(), labels, shown), None));
    }

    pub(crate) fn unparsed(&self, parts: &mut Vec<Part>) {
        self.unparsed_as(parts, "Answer");
    }

    pub(crate) fn unparsed_as(&self, parts: &mut Vec<Part>, label: &str) {
        if let Some(text) = self.reply.filter(|_| !self.failed() && !self.running()) {
            output(
                parts,
                label.into(),
                text.clone(),
                Format::Literal,
                Fold::OUTPUT,
                Vec::new(),
            );
        }
    }
}

pub(crate) fn state(kind: StateKind, words: impl Into<Text>) -> Part {
    Part::state(kind, words, None)
}

pub(crate) fn fact(icon: Option<Icon>, label: Option<&str>, text: impl Into<String>) -> Fact {
    Fact {
        icon,
        label: label.map(str::to_owned),
        text: text.into(),
        copies: None,
    }
}

pub(crate) fn row(
    label: impl Into<Text>,
    detail: Option<Text>,
    state: Option<(Tone, String)>,
) -> Row {
    Row {
        label: label.into(),
        agent: None,
        detail,
        state,
    }
}

pub(crate) fn caption(label: &str, facts: Vec<String>, copies: Option<Text>) -> Part {
    Part::Caption {
        label: label.into(),
        facts,
        copies,
    }
}

/// Words in a card, below a caption that copies them.
pub(crate) fn words(parts: &mut Vec<Part>, label: &str, facts: Vec<String>, text: impl Into<Text>) {
    let text = text.into();
    parts.push(caption(label, facts, Some(text.clone())));
    parts.push(Part::words(text));
}
