//! Small rules for words that several pages use.

use crate::clock::{Zone, written_at};

/// Where an ended command reads once the person stopped it.
pub const STOPPED_BY_YOU: &str = "Stopped by you";

/// `words` with its first letter a capital, to start a sentence or a title.
/// The other letters stay as they are.
pub fn capitalized(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// How long a call or a command took, in words: "840 ms", "3.2 s", "45 s",
/// "2 m 05 s", "1 h 20 m". A line of the chat, the page opened from it and the
/// call's window all say it this way.
pub fn duration(ms: u64) -> String {
    let ms = i64::try_from(ms).unwrap_or(i64::MAX);
    if ms < 1_000 {
        format!("{ms} ms")
    } else if ms < 10_000 {
        format!("{:.1} s", ms as f64 / 1_000.)
    } else if ms < 60_000 {
        format!("{:.0} s", ms as f64 / 1_000.)
    } else if ms < 3_600_000 {
        // Rounded to whole seconds before it is split, so the seconds
        // never read 60.
        let seconds = (ms + 500) / 1_000;
        format!("{} m {:02} s", seconds / 60, seconds % 60)
    } else {
        let minutes = ms.saturating_add(30_000) / 60_000;
        format!("{} h {:02} m", minutes / 60, minutes % 60)
    }
}

/// What a running call's view says of it, given when it started, if known:
/// "Running since 17:26.", with the day before the time when the call
/// started on a day before `now`'s, as one left running overnight did.
pub(crate) fn running_since(start: Option<u64>, now: u64, zone: Zone) -> String {
    let since = start
        .and_then(|ms| i64::try_from(ms).ok())
        .zip(i64::try_from(now).ok())
        .map(|(start, now)| written_at(start, now, zone))
        // Nothing words a time that no calendar reaches.
        .filter(|since| !since.is_empty());
    since.map_or_else(
        || "Running.".into(),
        |since| format!("Running since {since}."),
    )
}

/// How long a call may take at most. A limit is mostly set in whole minutes,
/// and then names no seconds.
pub fn limit(ms: u64) -> String {
    match ms / 60_000 {
        minutes @ 1..60 if ms.is_multiple_of(60_000) => format!("{minutes} min"),
        _ => duration(ms),
    }
}

/// A call's input or output laid out to read: indented when it is JSON, and
/// none when it isn't. Only the spacing between JSON's parts changes.
pub(crate) fn laid_out(raw: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

pub(crate) fn line_count(text: &str) -> String {
    count(text.lines().count() as u64, "line", "lines")
}

pub(crate) fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A whole number written in plain digits, with no sign.
pub(crate) fn number(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// The id of a Fonso, as every CortexKit module writes it. A call can name one
/// by its name in the same field, so the form is what tells the two apart.
pub(crate) fn is_agent_id(text: &str) -> bool {
    is_id(text, "agent_")
}

/// `prefix` and then nothing but hexadecimal digits, as Prefrontal's ids are.
pub(crate) fn is_id(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The value as text, unless it is no text or says nothing.
pub(crate) fn word(value: &serde_json::Value) -> Option<&str> {
    value.as_str().filter(|text| !text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_letter_becomes_a_capital() {
        assert_eq!(capitalized(""), "");
        assert_eq!(capitalized("two hours"), "Two hours");
        assert_eq!(capitalized("élan of GPT"), "Élan of GPT");
        assert_eq!(capitalized("5 minutes"), "5 minutes");
    }

    #[test]
    fn a_length_of_time_never_reads_sixty_of_a_unit() {
        for (ms, words) in [
            (840, "840 ms"),
            (3_200, "3.2 s"),
            (45_000, "45 s"),
            (119_700, "2 m 00 s"),
            (125_000, "2 m 05 s"),
            (4_800_000, "1 h 20 m"),
        ] {
            assert_eq!(duration(ms), words);
        }
        assert_eq!(limit(1_800_000), "30 min");
        assert_eq!(limit(90_000), "1 m 30 s");
        assert!(!duration(u64::MAX).is_empty());
    }
}
