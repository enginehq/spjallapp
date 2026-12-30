//! When something happened, as a person would say it.

use rune::time::LocalTime;
use spjallapp_model::Millis;

use crate::words::Words;

const DAY: i64 = 86_400_000;

/// The clock and the day it is, read once per drawing.
#[derive(Clone, Copy)]
pub struct Now {
    pub at: Millis,
    /// The person reads 14:05 rather than 2:05 PM.
    pub day_clock: bool,
}

impl Now {
    pub fn clock(&self, at: Millis) -> String {
        let t = LocalTime::at(at as i64);
        if self.day_clock {
            return format!("{:02}:{:02}", t.hour, t.minute);
        }
        let half = if t.hour < 12 { "AM" } else { "PM" };
        format!("{}:{:02} {half}", (t.hour + 11) % 12 + 1, t.minute)
    }

    /// For the divider above a day's messages.
    pub fn day(&self, at: Millis, w: &Words) -> String {
        match self.days_ago(at) {
            0 => w.today.into(),
            1 => w.yesterday.into(),
            _ => {
                let t = LocalTime::at(at as i64);
                let year = (LocalTime::at(self.at as i64).year != t.year).then_some(t.year);
                w.date(weekday(day_number(at)), t.day, t.month, year)
            }
        }
    }

    /// For the chat list: the clock today, then the weekday, then the date.
    pub fn short(&self, at: Millis, w: &Words) -> String {
        match self.days_ago(at) {
            0 => self.clock(at),
            1 => w.yesterday.into(),
            2..=6 => w.weekdays_short[weekday(day_number(at))].into(),
            _ => {
                let t = LocalTime::at(at as i64);
                w.short_date(t.day, t.month, t.year)
            }
        }
    }

    /// The clock, and the day before it unless that is today.
    pub fn at(&self, at: Millis, w: &Words) -> String {
        match self.days_ago(at) {
            0 => self.clock(at),
            1 => format!("{} {}", w.yesterday.to_lowercase(), self.clock(at)),
            _ => format!("{} {}", self.short(at, w), self.clock(at)),
        }
    }

    /// Something that has yet to come.
    pub fn until(&self, at: Millis, w: &Words) -> String {
        let clock = self.clock(at);
        if self.days_ago(at) == 0 {
            return clock;
        }
        let t = LocalTime::at(at as i64);
        format!("{}, {clock}", w.date(weekday(day_number(at)), t.day, t.month, None))
    }

    fn days_ago(&self, at: Millis) -> i64 {
        day_number(self.at) - day_number(at)
    }
}

fn day_number(at: Millis) -> i64 {
    let at = at as i64;
    (at + LocalTime::at(at).offset as i64 * 1000).div_euclid(DAY)
}

/// 0 is Monday; 1970 began on a Thursday.
fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

pub fn length(millis: u64) -> String {
    let s = millis.div_ceil(1000);
    format!("{}:{:02}", s / 60, s % 60)
}

/// How long a call was.
pub fn spoken(millis: u64, w: &Words) -> String {
    let s = millis / 1000;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} {}", w.seconds),
        (0, m, _) => format!("{m} {}", w.minutes),
        (h, m, _) => format!("{h} {} {m} {}", w.hours, w.minutes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::words::WORDS;

    #[test]
    fn days_are_named_from_the_nearest() {
        // 2026-12-28, a Monday, noon UTC: the same day anywhere this is run.
        let monday = 1_798_459_200_000;
        let now = Now { at: monday, day_clock: true };
        let en = &WORDS;
        assert_eq!(now.day(monday, en), "Today");
        assert_eq!(now.day(monday - DAY as u64, en), "Yesterday");
        assert_eq!(now.day(monday - 4 * DAY as u64, en), "Thursday 24 December");
        assert_eq!(now.short(monday - 4 * DAY as u64, en), "Thu");
        assert_eq!(now.day(monday - 362 * DAY as u64, en), "Wednesday 31 December 2025");
        assert_eq!(length(14_000), "0:14");
        assert_eq!(spoken(41_900, en), "41 sec");
        assert_eq!(spoken(725_000, en), "12 min");
        assert_eq!(spoken(3_725_000, en), "1 h 2 min");
    }
}
