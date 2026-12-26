//! The calendar used to word an already known time.

#[cfg(feature = "local-zone")]
use chrono::Local;
use chrono::{
    DateTime, Datelike, FixedOffset, MappedLocalTime, NaiveDate, NaiveDateTime, Offset, TimeZone,
    Utc,
};

/// The time zone a time of day is worded in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zone {
    /// The zone of the computer this runs on.
    #[cfg(feature = "local-zone")]
    Local,
    #[default]
    Utc,
    /// For a caller that can only say how far its clock is from UTC, in
    /// minutes east. There are two numbers because a call can have started
    /// before a daylight-saving change: `now` is for the present moment, and
    /// `at` for the time that is worded.
    Offsets { now: i32, at: i32 },
}

/// The furthest moment from 1970, in milliseconds, that is read as a time.
/// chrono panics when a zone's offset carries a moment past the last year it
/// can count to, and a call's times are whatever its record says.
const FURTHEST: i64 = 8_200_000_000_000_000;

impl Zone {
    pub fn at(self, ms: i64) -> Option<DateTime<Self>> {
        if !(-FURTHEST..=FURTHEST).contains(&ms) {
            return None;
        }
        self.timestamp_millis_opt(ms).single()
    }

    /// The same for the present moment, whose offset can be another.
    fn now(self, ms: i64) -> Option<DateTime<Self>> {
        match self {
            Self::Offsets { now, .. } => Self::Offsets { now, at: now }.at(ms),
            zone => zone.at(ms),
        }
    }
}

/// Keep the zone as well as the offset: a calendar may cross a daylight-saving
/// change, so a date on another day must ask the zone for its own offset.
#[derive(Clone, Copy, Debug)]
pub struct ZoneOffset(Zone, FixedOffset);

impl Offset for ZoneOffset {
    fn fix(&self) -> FixedOffset {
        self.1
    }
}

impl std::fmt::Display for ZoneOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.1.fmt(f)
    }
}

/// `minutes` east of UTC. An offset of a day or more isn't one, and reads as
/// none at all.
fn fixed(minutes: i32) -> FixedOffset {
    minutes
        .checked_mul(60)
        .and_then(FixedOffset::east_opt)
        .unwrap_or_else(|| Utc.fix())
}

impl TimeZone for Zone {
    type Offset = ZoneOffset;

    fn from_offset(offset: &Self::Offset) -> Self {
        offset.0
    }

    #[cfg_attr(not(feature = "local-zone"), allow(unused_variables))]
    fn offset_from_local_date(&self, local: &NaiveDate) -> MappedLocalTime<Self::Offset> {
        match self {
            #[cfg(feature = "local-zone")]
            Self::Local => Local
                .offset_from_local_date(local)
                .map(|offset| ZoneOffset(*self, offset)),
            Self::Utc => MappedLocalTime::Single(ZoneOffset(*self, Utc.fix())),
            Self::Offsets { at, .. } => MappedLocalTime::Single(ZoneOffset(*self, fixed(*at))),
        }
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> MappedLocalTime<Self::Offset> {
        match self {
            #[cfg(feature = "local-zone")]
            Self::Local => Local
                .offset_from_local_datetime(local)
                .map(|offset| ZoneOffset(*self, offset)),
            _ => self.offset_from_local_date(&local.date()),
        }
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> Self::Offset {
        ZoneOffset(
            *self,
            match self {
                #[cfg(feature = "local-zone")]
                Self::Local => Local.offset_from_utc_date(utc),
                Self::Utc => Utc.offset_from_utc_date(utc).fix(),
                Self::Offsets { at, .. } => fixed(*at),
            },
        )
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
        match self {
            #[cfg(feature = "local-zone")]
            Self::Local => ZoneOffset(*self, Local.offset_from_utc_datetime(utc)),
            _ => self.offset_from_utc_date(&utc.date()),
        }
    }
}

/// When a message was written, as the line beside it says it: the time of
/// day alone for one written today ("17:26"), and the day before it for an
/// older one ("12 Nov 17:26"), with the year when that isn't this year.
/// `now` tells today from other days.
pub fn written_at(ms: i64, now: i64, zone: Zone) -> String {
    dated(ms, now, zone, "%H:%M")
}

/// The rule of [`written_at`], with `time` the format of the time of day.
pub fn dated(ms: i64, now: i64, zone: Zone, time: &'static str) -> String {
    let (Some(then), Some(now)) = (zone.at(ms), zone.now(now)) else {
        return String::new();
    };
    let format = if then.date_naive() == now.date_naive() {
        time.to_owned()
    } else if then.year() == now.year() {
        format!("%-d %b {time}")
    } else {
        format!("%-d %b %Y {time}")
    };
    then.format(&format).to_string()
}

#[cfg(test)]
mod tests {
    use super::{Zone, written_at};

    /// Milliseconds at a moment in UTC, so the words are known exactly.
    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 5)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    #[test]
    fn today_reads_as_the_time_and_other_days_name_the_day() {
        let now = utc(2026, 12, 4, 18, 0);
        for (then, words) in [
            (utc(2026, 12, 4, 17, 26), "17:26"),
            (utc(2026, 11, 12, 17, 26), "12 Nov 17:26"),
            (utc(2025, 11, 12, 17, 26), "12 Nov 2025 17:26"),
        ] {
            assert_eq!(written_at(then, now, Zone::Utc), words);
        }
    }

    #[test]
    fn a_time_before_a_clock_change_has_its_own_offset() {
        // Berlin went from UTC+2 to UTC+1 on 25 October 2026.
        let zone = Zone::Offsets { now: 60, at: 120 };
        let now = utc(2026, 10, 25, 9, 0);
        assert_eq!(
            written_at(utc(2026, 10, 24, 21, 30), now, zone),
            "24 Oct 23:30"
        );
        // Half an hour later it was already the 25th there.
        assert_eq!(written_at(utc(2026, 10, 24, 22, 30), now, zone), "00:30");
    }

    #[test]
    fn a_time_or_an_offset_out_of_range_never_panics() {
        let day = Zone::Offsets {
            now: 1_439,
            at: -1_439,
        };
        for ms in [i64::MIN, i64::MAX, super::FURTHEST, -super::FURTHEST, 0] {
            written_at(ms, ms, day);
            written_at(0, ms, day);
        }
        assert_eq!(written_at(i64::MAX, 0, Zone::Utc), "");
        let far = Zone::Offsets {
            now: i32::MAX,
            at: i32::MIN,
        };
        assert_eq!(written_at(0, 0, far), "00:00");
    }
}
