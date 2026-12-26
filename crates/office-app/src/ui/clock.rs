//! The time of one frame. All of it comes from the caller, so that a test or a capture can repeat it.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

const SHORT_TIME: &str = "%H:%M";
const TODAY: &str = "today %H:%M";
const TOMORROW: &str = "tomorrow %H:%M";
const YESTERDAY: &str = "yesterday %H:%M";
const SHORT_DATE: &str = "%b %d";
const FULL_TIME: &str = "%b %d, %H:%M";
const LETTER_TODAY: &str = "Today, %H:%M";
const LETTER_YESTERDAY: &str = "Yesterday, %H:%M";
const RESET_TODAY: &str = "Resets at %H:%M";
const RESET_THIS_YEAR: &str = "Resets %a, %b %d %H:%M";
const RESET_LATER: &str = "Resets %Y-%m-%d %H:%M";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeFormat {
    /// The time of today, or the date of another day.
    Short,
    /// The time of today, or the date and time of another day.
    Message,
    /// The time with the day in words, if it is near.
    Day,
    /// The day in words, if it is near, or the date. Then the time.
    Letter,
    /// The date and time.
    Full,
}

/// Seconds that some animations are ahead of the others. The app does not use it. The capture tool needs
/// it, because a reference picture has the state of each animation at another time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Phases {
    pub caret: f64,
    pub people: f64,
    pub props: f64,
}

#[derive(Clone, Debug)]
pub struct Clock {
    /// Seconds since the start of the app.
    pub elapsed: f64,
    /// Seconds since the last frame.
    pub delta: f32,
    /// Unix time in seconds.
    pub now: i64,
    pub zone: TimeZone,
    pub phases: Phases,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            elapsed: 0.0,
            delta: 0.0,
            now: 0,
            zone: TimeZone::UTC,
            phases: Phases::default(),
        }
    }
}

impl Clock {
    /// Seconds after midnight.
    pub fn day_seconds(&self) -> u32 {
        let time = self.local(self.now).map(|time| time.time());
        time.map_or(0, |time| {
            u32::from(time.hour() as u8) * 3600
                + u32::from(time.minute() as u8) * 60
                + u32::from(time.second() as u8)
        })
    }

    fn local(&self, at: i64) -> Option<jiff::Zoned> {
        let time = Timestamp::from_second(at).ok()?;
        Some(time.to_zoned(self.zone.clone()))
    }

    /// The day of today.
    pub fn date(&self) -> Option<Date> {
        Some(self.local(self.now)?.date())
    }

    /// When a usage limit starts again.
    pub fn reset_text(&self, at: i64) -> Option<String> {
        let (time, today) = (self.local(at).filter(|_| at > 0)?, self.local(self.now)?);
        let format = if time.date() == today.date() {
            RESET_TODAY
        } else if time.year() == today.year() {
            RESET_THIS_YEAR
        } else {
            RESET_LATER
        };
        Some(time.strftime(format).to_string())
    }

    /// Local time of Unix seconds. Empty without a time.
    pub fn text(&self, at: i64, format: TimeFormat) -> String {
        let (Some(time), Some(today)) = (self.local(at), self.local(self.now)) else {
            return String::new();
        };
        if at <= 0 {
            return String::new();
        }
        let same_day = time.date() == today.date();
        let near = |day: Result<Date, _>| day.is_ok_and(|day| day == time.date());
        let format = match format {
            TimeFormat::Day if same_day => TODAY,
            TimeFormat::Day if near(today.date().tomorrow()) => TOMORROW,
            TimeFormat::Day if near(today.date().yesterday()) => YESTERDAY,
            TimeFormat::Letter if same_day => LETTER_TODAY,
            TimeFormat::Letter if near(today.date().yesterday()) => LETTER_YESTERDAY,
            TimeFormat::Short | TimeFormat::Message if same_day => SHORT_TIME,
            TimeFormat::Short => SHORT_DATE,
            TimeFormat::Message | TimeFormat::Day | TimeFormat::Letter | TimeFormat::Full => {
                FULL_TIME
            }
        };
        time.strftime(format).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_today_are_short() {
        // 2026-12-24 16:05 UTC.
        let at = 1_798_128_300;
        let clock = Clock {
            now: at + 60,
            ..Clock::default()
        };
        assert_eq!(clock.text(at, TimeFormat::Message), "16:05");
        assert_eq!(clock.text(at, TimeFormat::Full), "Dec 24, 16:05");
        assert_eq!(clock.text(at - 86400, TimeFormat::Short), "Dec 23");
        assert_eq!(clock.text(at - 86400, TimeFormat::Message), "Dec 23, 16:05");
        assert_eq!(clock.text(0, TimeFormat::Full), "");
        let day = |days: i64| clock.text(at + days * 86400, TimeFormat::Day);
        assert_eq!(
            [-2, -1, 0, 1, 2].map(day),
            [
                "Dec 22, 16:05",
                "yesterday 16:05",
                "today 16:05",
                "tomorrow 16:05",
                "Dec 26, 16:05"
            ]
        );
        let reset = |at| clock.reset_text(at).unwrap();
        assert_eq!(reset(at), "Resets at 16:05");
        assert_eq!(reset(at + 3 * 86400), "Resets Sun, Dec 27 16:05");
        assert_eq!(reset(at + 10 * 86400), "Resets 2027-01-03 16:05");
        assert_eq!(clock.reset_text(0), None);
        assert_eq!(clock.day_seconds(), (16 * 60 + 6) * 60);
    }

    #[test]
    fn a_letter_tells_its_day() {
        // 2026-12-24 16:05 UTC.
        let at = 1_798_128_300;
        let clock = Clock {
            now: at,
            ..Clock::default()
        };
        let day = |days: i64| clock.text(at + days * 86400, TimeFormat::Letter);
        assert_eq!(
            [-2, -1, 0].map(day),
            ["Dec 22, 16:05", "Yesterday, 16:05", "Today, 16:05"]
        );
    }
}
