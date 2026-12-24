use super::{Cursor, FallbackText, Output, REPLY_BYTES, REPLY_SCALARS};
use crate::catalog::Catalog;

/// Final-parse, nonoverlapping replacements in source-byte order. Failed tags
/// are omitted, leaving their exact literal source in the export (§11.3).
pub(crate) struct Replacement<'a> {
    pub start: usize,
    pub end: usize,
    pub content: Content<'a>,
}

pub(crate) enum Content<'a> {
    /// Values for the catalog's placeholders, taken from a successfully rendered
    /// tag (for example label, children, body, citation index, or point count n).
    Tag {
        name: &'a str,
        fields: &'a [(&'a str, &'a str)],
    },
    Reference {
        tool: Option<&'a str>,
    },
}

/// Export the supplied reply source using the final parse's replacements, not
/// any temporary rendering made while chunks were arriving. Replacement offsets
/// refer to the supplied source, before UTF-8 repair.
///
/// `readable` asks for the text an app draws when it doesn't hold the reply's
/// catalog: a `Table` becomes its `rows` field (header and tab-separated
/// rows) and a `Badge` its bare `label`, where the catalog's text forms give
/// only `[table: N rows]` and `[label]`. Every other tag keeps its text form.
pub(crate) fn plain_text(
    source: &[u8],
    replacements: &[Replacement<'_>],
    readable: bool,
) -> FallbackText {
    let mut input = Cursor::new(source, REPLY_BYTES);
    let mut output = Output::new(REPLY_SCALARS, false);
    let mut replacements = replacements.iter().peekable();
    if input.starts(b"\xef\xbb\xbf") {
        input.pos += 3;
    }
    while !output.full() && input.peek().is_some() {
        while replacements.peek().is_some_and(|r| r.start < input.pos) {
            replacements.next();
        }
        if let Some(replacement) = replacements
            .peek()
            .filter(|r| r.start == input.pos && r.end > r.start && r.end <= input.bytes.len())
        {
            match &replacement.content {
                Content::Tag { name, fields } => {
                    let readable_field = match *name {
                        "Table" if readable => Some("rows"),
                        "Badge" if readable => Some("label"),
                        _ => None,
                    }
                    .and_then(|key| fields.iter().find(|(k, _)| *k == key));
                    if let Some((_, value)) = readable_field {
                        input.pos = replacement.end;
                        output.write(value);
                        replacements.next();
                        continue;
                    }
                    if let Some(template) = Catalog::shared()
                        .components
                        .get(*name)
                        .filter(|component| component.profiles.iter().any(|p| p == "reply"))
                        .and_then(|component| component.rules.get("states"))
                        .and_then(|states| states["text"].as_str())
                    {
                        input.pos = replacement.end;
                        text_form(&mut output, template, fields);
                        replacements.next();
                        continue;
                    }
                }
                Content::Reference { tool } => {
                    input.pos = replacement.end;
                    if let Some(tool) = tool {
                        output.write("[output of ");
                        output.write(tool);
                        output.push(']');
                    } else {
                        output.write("[tool output]");
                    }
                    replacements.next();
                    continue;
                }
            }
        }
        if let Some(ch) = input.source_char() {
            output.push(ch);
        }
    }
    output.finish(&input, true)
}

/// Writes a catalog text form with its placeholders' values. A value the tag
/// doesn't have takes the colon beside it along, so a box without a title
/// doesn't read as ": its words".
fn text_form(output: &mut Output, template: &str, fields: &[(&str, &str)]) {
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}').map(|end| start + end) else {
            output.write(rest);
            return;
        };
        let key = &rest[start + 1..end];
        let mut after = &rest[end + 1..];
        let value = fields.iter().find(|(name, _)| *name == key);
        let counts = key == "n" || key == "N";
        let mut before = &rest[..start];
        if value.is_none() && !counts {
            before = before.strip_suffix(": ").unwrap_or(before);
            after = after.strip_prefix(": ").unwrap_or(after);
        }
        output.write(before);
        if let Some((_, value)) = value {
            output.write(value);
        } else if counts {
            // A count the reply doesn't know, because the data it counts hasn't
            // loaded: the noun after it says so instead of a made-up 0
            // ("places not loaded").
            let noun = after.strip_prefix(' ').unwrap_or(after);
            let len = noun
                .find(|c: char| !c.is_alphanumeric())
                .unwrap_or(noun.len());
            output.write(&noun[..len]);
            output.write(" not loaded");
            after = &noun[len..];
        }
        if output.full() {
            output.cut |= !after.is_empty();
            return;
        }
        rest = after;
    }
    output.write(rest);
}
