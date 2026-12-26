//! One message of a worker's chat, as a read of its work prints it. A call in
//! it is shown as that call's own page would be.

use serde_json::Value;

use crate::{
    Call, RawValue, Shown, Text, choose,
    held::caption,
    view::{Fold, Format, HintStyle, Part, View},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Message<'a> {
    number: u64,
    role: &'a str,
    start: u64,
    end: u64,
    total: u64,
    parts: Vec<MessagePart<'a>>,
}

#[derive(Debug, PartialEq, Eq)]
enum MessagePart<'a> {
    Text(&'a str),
    Literal(&'a str),
    Tool {
        name: &'a str,
        input: &'a str,
        output: &'a str,
        shortened: bool,
    },
}

pub(super) fn parse(text: &str) -> Option<Message<'_>> {
    let (header, body) = text.split_once('\n')?;
    let (number, rest) = header.strip_prefix('[')?.split_once("] ")?;
    let (role, range) = rest.split_once(" · characters ")?;
    if !token(role) {
        return None;
    }
    let (start, rest) = range.split_once('-')?;
    let (end, total) = rest.trim_end_matches('\r').split_once(" of ")?;
    let (number, start, end, total) = (
        number.parse().ok()?,
        start.parse().ok()?,
        end.parse().ok()?,
        total.parse().ok()?,
    );
    if start > end || end > total {
        return None;
    }

    let mut parts = Vec::new();
    let mut offset = 0_usize;
    let mut chunk = 0;
    for line in body.split_inclusive('\n') {
        if marker(line.trim_end_matches(['\r', '\n'])).is_some() && offset > chunk {
            // The newline before a new tool separates parts; keep the rest of the text as sent.
            let part = body.get(chunk..offset.checked_sub(1)?)?;
            parts.extend(parse_part(part, role, false));
            chunk = offset;
        }
        offset += line.len();
    }
    parts.extend(parse_part(body.get(chunk..)?, role, end < total));
    Some(Message {
        number,
        role,
        start,
        end,
        total,
        parts,
    })
}

fn token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}

fn marker(line: &str) -> Option<&str> {
    line.strip_prefix("T: ").filter(|name| token(name))
}

fn parse_part<'a>(part: &'a str, role: &str, shortened: bool) -> Option<MessagePart<'a>> {
    if part.trim().is_empty() {
        return None;
    }
    let (line, rest) = part.split_once('\n').unwrap_or((part, ""));
    let Some(name) = marker(line.trim_end_matches('\r')) else {
        return Some(MessagePart::Text(part));
    };
    let answer = |text: &'a str| {
        text.strip_prefix("output: ")
            .or_else(|| (text == "output:").then_some(""))
    };
    if role == "tool"
        && name == "result"
        && let Some(text) = answer(rest)
    {
        return Some(MessagePart::Literal(text));
    }
    if let Some((request, result)) = rest.split_once('\n')
        && let Some(input) = request.strip_prefix("input: ")
        && serde_json::from_str::<Value>(input).is_ok()
        && let Some(output) = answer(result)
    {
        return Some(MessagePart::Tool {
            name,
            input,
            output,
            shortened,
        });
    }
    Some(MessagePart::Literal(part))
}

impl Message<'_> {
    pub(super) fn append(self, parts: &mut Vec<Part>, outer: &Call<'_>) {
        // Cut from the outer call's result, so all of them are ranges of it.
        let shared = |text: &str| {
            let whole = outer.output.text.as_ref();
            whole.map_or_else(|| text.into(), |whole| whole.share(text))
        };
        let mut header = format!("Message {} · {}", self.number, self.role);
        if self.start != 0 || self.end != self.total {
            header.push_str(&format!(
                " · characters {}–{} of {}",
                self.start, self.end, self.total
            ));
        }
        parts.push(Part::Hint {
            text: header.into(),
            style: HintStyle::Quiet,
        });
        for part in self.parts {
            match part {
                MessagePart::Text(text) => parts.push(Part::words(shared(text))),
                MessagePart::Literal(text) => card(parts, shared(text), Format::Literal),
                MessagePart::Tool {
                    name,
                    input,
                    output: text,
                    shortened,
                } => {
                    let (input, text) = (shared(input), shared(text));
                    if let Some(view) = built(outer, name, &input, &text, shortened) {
                        if let Some(head) = view.head {
                            parts.push(caption(
                                &head.title,
                                head.beside.into_iter().collect(),
                                None,
                            ));
                            parts.extend(head.outcome.map(Part::Outcome));
                        }
                        parts.extend(view.parts);
                    } else {
                        parts.push(caption(name, Vec::new(), Some(input.clone())));
                        card(parts, input, Format::Json);
                        card(parts, text, Format::Literal);
                    }
                }
            }
        }
    }
}

fn card(parts: &mut Vec<Part>, text: Text, format: Format) {
    if !text.trim().is_empty() {
        parts.push(Part::Output {
            text,
            fold: Fold::OUTPUT,
            format,
        });
    }
}

/// The page of a call inside the outer call's reply.
fn built(
    outer: &Call<'_>,
    name: &str,
    input: &Text,
    output: &Text,
    shortened: bool,
) -> Option<View> {
    let input = RawValue {
        text: Some(input.clone()),
        ..RawValue::default()
    };
    let output = RawValue {
        text: Some(output.clone()),
        shortened,
        ..RawValue::default()
    };
    // The transcript carries only the call's text, not its provider's page or
    // records, and the reply already holds it whole, as it was written.
    match choose(&Call {
        now: outer.now,
        zone: outer.zone,
        name_of: outer.name_of,
        ..Call::new(name, &input, &output)
    }) {
        Shown::Built { view } if view.head.is_some() => Some(view),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
