//! The messages above a chat's list that its Simple view shows, as far as
//! somebody looked.
//!
//! They were picked out from hundreds of steps of work, so they can't join the
//! list, which has no holes. They are kept beside it, or each look at the same
//! page would ask the runner for them again.

use std::collections::BTreeMap;

use super::held;
use super::pack::{Packed, Packer};
use crate::source::Row;

/// How many bytes they may take. The newest go first, since a person who reads
/// upwards has left them behind.
const MOST: usize = 4 * 1024 * 1024;

/// One stretch of the chat.
#[derive(Debug, Default)]
pub struct Apart {
    /// The history they were read from. The runner gives it a new version when
    /// it changes any stored message.
    version: Option<u64>,
    /// Every message from `from` up to `end` that the view shows is here.
    from: u64,
    end: u64,
    /// Nothing stands before them.
    start: bool,
    messages: BTreeMap<u64, Packed>,
    bytes: usize,
    packer: Packer,
}

impl Apart {
    /// Takes what the messages from `from` up to `end` have for the view. Two
    /// stretches that don't meet can't both be kept, and the newer one is.
    pub fn take(&mut self, version: Option<u64>, from: u64, end: u64, start: bool, rows: &[Row]) {
        let meets = from <= self.from && self.from <= end;
        if version.is_none() || version != self.version || !meets {
            *self = Self::default();
            self.version = version;
            self.end = end;
        }
        self.from = from;
        self.end = self.end.max(end);
        self.start = start;
        for row in rows {
            let Some(ordinal) = row.ordinal else {
                continue;
            };
            let packed = held::pack_row(row, &mut self.packer);
            self.bytes += packed.size();
            if let Some(before) = self.messages.insert(ordinal, packed) {
                self.bytes -= before.size();
            }
        }
        while self.bytes > MOST && self.messages.len() > 1 {
            let Some((last, packed)) = self.messages.pop_last() else {
                break;
            };
            self.bytes -= packed.size();
            self.end = last;
        }
    }

    /// The newest `many` of what stands before the number `end`, where they
    /// begin, and whether the chat begins there. `None` when nobody looked there
    /// yet, or the history isn't of this version.
    pub fn before(
        &self,
        version: Option<u64>,
        end: u64,
        many: usize,
    ) -> Option<(Vec<Row>, u64, bool)> {
        if version.is_none() || version != self.version || end <= self.from || end > self.end {
            return None;
        }
        let held = self.messages.range(..end).rev().take(many + 1);
        let mut held: Vec<(&u64, &Packed)> = held.collect();
        let more = held.len() > many;
        held.truncate(many);
        held.reverse();
        let unpack = |packed| held::unpack_row(packed, &self.packer);
        let rows: Option<_> = held.iter().map(|(_, packed)| unpack(packed)).collect();
        let (from, start) = match held.first().filter(|_| more) {
            Some((ordinal, _)) => (**ordinal, false),
            None => (self.from, self.start),
        };
        Some((rows?, from, start))
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(at: u64, text: &str) -> Row {
        Row {
            mid: format!("m{at}"),
            ordinal: Some(at),
            written_at: None,
            display: json!({"id": format!("m{at}"), "text": text}),
            results: Vec::new(),
            run: None,
        }
    }

    fn numbers(apart: &Apart, version: u64, end: u64) -> Option<(Vec<u64>, u64, bool)> {
        let (rows, from, start) = apart.before(Some(version), end, 3)?;
        Some((
            rows.iter().filter_map(|row| row.ordinal).collect(),
            from,
            start,
        ))
    }

    #[test]
    fn stretches_that_meet_are_one() {
        let mut apart = Apart::default();
        assert_eq!(numbers(&apart, 1, 10), None);
        apart.take(Some(1), 50, 100, false, &[row(60, "a"), row(90, "b")]);
        assert_eq!(numbers(&apart, 1, 100), Some((vec![60, 90], 50, false)));
        assert_eq!(numbers(&apart, 1, 70), Some((vec![60], 50, false)));
        for unknown in [50, 101] {
            assert_eq!(numbers(&apart, 1, unknown), None);
        }
        // The place a page ends at can stand in the middle of a message.
        apart.take(Some(1), 1, 61, true, &[row(20, "c"), row(60, "a")]);
        assert_eq!(numbers(&apart, 1, 100), Some((vec![20, 60, 90], 1, true)));
        assert_eq!(numbers(&apart, 2, 100), None);
        let two = apart.before(Some(1), 100, 2).unwrap();
        assert_eq!((two.0.len(), two.1, two.2), (2, 60, false));

        apart.take(Some(2), 10, 20, false, &[row(15, "d")]);
        assert_eq!(numbers(&apart, 2, 20), Some((vec![15], 10, false)));
        assert_eq!(numbers(&apart, 2, 100), None);
        apart.take(Some(2), 200, 300, false, &[row(250, "e")]);
        assert_eq!(numbers(&apart, 2, 20), None);
    }

    #[test]
    fn the_newest_go_when_there_are_too_many() {
        // Words that don't get smaller.
        let noise = |mut at: u64| -> String {
            let next = |_| {
                at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                char::from(b'!' + (at >> 33) as u8 % 90)
            };
            (0..1_000_000).map(next).collect()
        };
        let mut apart = Apart::default();
        for at in (1..=8).rev() {
            apart.take(
                Some(1),
                at * 10,
                at * 10 + 10,
                at == 1,
                &[row(at * 10, &noise(at))],
            );
            assert!(apart.bytes() <= MOST);
        }
        let (held, from, start) = numbers(&apart, 1, 40).unwrap();
        assert_eq!((held, from, start), (vec![10, 20, 30], 10, true));
        assert_eq!(numbers(&apart, 1, 90), None);
    }
}
