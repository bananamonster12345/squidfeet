//! When a schedule is due. Patterns have the five usual fields: minute, hour, day, month, weekday.
//!
//! When clocks are put forward, a fixed time that does not exist that day runs right after the gap.
//! When they are put back, a fixed time that exists twice runs once.

use croner::{
    Cron,
    parser::{CronParser, Seconds, Year},
};
use jiff::{Timestamp, tz::TimeZone};

fn parse(cron: &str, timezone: &str) -> Result<(Cron, TimeZone), String> {
    let parser = CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .build();
    let cron = parser
        .parse(cron)
        .map_err(|e| format!("The schedule is not valid: {e}"))?;
    let zone = TimeZone::get(timezone).map_err(|_| format!("The time zone “{timezone}” does not exist."))?;
    Ok((cron, zone))
}

pub fn check(cron: &str, timezone: &str) -> Result<(), String> {
    match next(cron, timezone, Timestamp::now().as_second())? {
        Some(_) => Ok(()),
        None => Err("The schedule never happens.".into()),
    }
}

/// The first due time after `after`. Both are seconds since 1970.
pub fn next(cron: &str, timezone: &str, after: i64) -> Result<Option<i64>, String> {
    let (cron, zone) = parse(cron, timezone)?;
    let after = Timestamp::from_second(after)
        .map_err(|e| e.to_string())?
        .to_zoned_datetime(zone);
    Ok(cron
        .find_next_occurrence(&after, false)
        .ok()
        .map(|t| t.timestamp().as_second()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(cron: &str, zone: &str, after: &str, count: usize) -> Vec<String> {
        let mut now = after.parse::<Timestamp>().unwrap().as_second();
        let mut found = vec![];
        for _ in 0..count {
            now = next(cron, zone, now).unwrap().unwrap();
            found.push(Timestamp::from_second(now).unwrap().to_string());
        }
        found
    }

    #[test]
    fn local_time_is_used() {
        let found = times("0 9 * * MON-FRI", "Asia/Singapore", "2026-12-24T01:00:00Z", 2);
        assert_eq!(found, ["2026-12-25T01:00:00Z", "2026-12-28T01:00:00Z"]);
        assert_eq!(
            times("*/15 * * * *", "UTC", "2026-12-24T01:07:00Z", 1),
            ["2026-12-24T01:15:00Z"]
        );
    }

    #[test]
    fn clock_changes_neither_lose_nor_repeat_a_run() {
        // New York goes from 02:00 to 03:00 on 14 March 2027, and repeats 01:00 to 02:00 on 7 November.
        let spring = times("30 2 * * *", "America/New_York", "2027-03-13T12:00:00Z", 2);
        assert_eq!(spring, ["2027-03-14T07:00:00Z", "2027-03-15T06:30:00Z"]);
        let autumn = times("30 1 * * *", "America/New_York", "2027-11-06T12:00:00Z", 2);
        assert_eq!(autumn, ["2027-11-07T05:30:00Z", "2027-11-08T06:30:00Z"]);
    }

    #[test]
    fn mistakes_are_found() {
        for (cron, zone) in [
            ("", "UTC"),
            ("61 * * * *", "UTC"),
            ("* * * * * *", "UTC"),
            ("0 0 30 2 *", "UTC"),
            ("0 9 * * *", "Asia/Atlantis"),
        ] {
            assert!(check(cron, zone).is_err(), "{cron} {zone}");
        }
        assert!(check("0 9 * * *", "Asia/Singapore").is_ok());
    }
}
