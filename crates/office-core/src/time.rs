//! Unix times in seconds.

use jiff::Timestamp;
use jiff::tz::TimeZone;

const LOCAL_FORMAT: &str = "%Y-%m-%d %H:%M %Z";

pub fn now() -> i64 {
    Timestamp::now().as_second()
}

/// Local time in the form "2026-01-31 14:05 CET".
pub fn local_text(at: i64) -> String {
    text_in(at, TimeZone::system())
}

fn text_in(at: i64, zone: TimeZone) -> String {
    match Timestamp::from_second(at) {
        Ok(time) => time.to_zoned(zone).strftime(LOCAL_FORMAT).to_string(),
        Err(_) => format!("Unix time {at}"),
    }
}

/// Read an ISO 8601 time with a time zone. The result is rounded to seconds.
pub fn parse(text: &str) -> Option<i64> {
    let time: Timestamp = text.parse().ok()?;
    Some(time.as_millisecond().saturating_add(500).div_euclid(1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_need_a_zone() {
        assert_eq!(
            parse("2026-12-16T16:59:59.943256+00:00"),
            Some(1_797_440_400)
        );
        assert_eq!(parse("2099-01-01T00:00:00Z"), Some(4_070_908_800));
        assert_eq!(parse("2026-12-16T16:59:59"), None);
        assert_eq!(parse("tomorrow"), None);
    }

    #[test]
    fn local_text_has_the_zone_name() {
        assert_eq!(
            text_in(1_797_440_400, TimeZone::UTC),
            "2026-12-16 17:00 UTC"
        );
    }
}
