//! Dates and times on the local clock, for what adtwrap writes down: the day a package was
//! changed, built or tested, and when.
//!
//! Windows says what the local time is (`SystemTimeToTzSpecificLocalTime`, daylight saving
//! included); the calendar arithmetic is done here. Elsewhere it is UTC.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A moment on the local clock, to the second, with its offset from UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// Minutes ahead of UTC.
    pub offset_minutes: i32,
    /// Seconds since 1970 (UTC).
    pub epoch: i64,
}

impl LocalTime {
    pub fn now() -> Self {
        Self::at(SystemTime::now())
    }

    pub fn at(t: SystemTime) -> Self {
        let epoch = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
        };
        let offset = offset_seconds(epoch);
        let (date, secs) = split(epoch + offset);
        let (year, month, day) = civil_from_days(date);
        Self {
            year,
            month,
            day,
            hour: secs / 3600,
            minute: secs / 60 % 60,
            second: secs % 60,
            offset_minutes: i32::try_from(offset / 60).unwrap_or(0),
            epoch,
        }
    }

    /// `2026-11-17`.
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// RFC 3339 with the local offset: `2026-11-17T14:05:09+01:00`.
    pub fn rfc3339(&self) -> String {
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let off = self.offset_minutes.unsigned_abs();
        format!(
            "{}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
            self.date(),
            self.hour,
            self.minute,
            self.second,
            off / 60,
            off % 60
        )
    }
}

/// Seconds since 1970 split into whole days and the seconds into the last one.
fn split(secs: i64) -> (i64, u32) {
    let day = secs.div_euclid(86_400);
    (day, u32::try_from(secs.rem_euclid(86_400)).unwrap_or(0))
}

/// The date `days` after 1970-01-01 (H. Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (
        i32::try_from(year).unwrap_or(i32::MAX),
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

/// Days from 1970-01-01 to the date (H. Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// How far the local clock is ahead of UTC at `epoch`, in seconds.
#[cfg(windows)]
#[allow(unsafe_code)]
fn offset_seconds(epoch: i64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;

    let (days, secs) = split(epoch);
    let (year, month, day) = civil_from_days(days);
    let field = |v: i64| u16::try_from(v).unwrap_or(0);
    let utc = SYSTEMTIME {
        wYear: field(i64::from(year)),
        wMonth: field(i64::from(month)),
        wDayOfWeek: 0,
        wDay: field(i64::from(day)),
        wHour: field(i64::from(secs / 3600)),
        wMinute: field(i64::from(secs / 60 % 60)),
        wSecond: field(i64::from(secs % 60)),
        wMilliseconds: 0,
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: both structures live until the call returns; no time zone is passed, so the
    // one Windows is set to is used.
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &raw const utc, &raw mut local) }.is_err() {
        return 0;
    }
    let local_secs = days_from_civil(
        i64::from(local.wYear),
        i64::from(local.wMonth),
        i64::from(local.wDay),
    ) * 86_400
        + i64::from(local.wHour) * 3600
        + i64::from(local.wMinute) * 60
        + i64::from(local.wSecond);
    local_secs - epoch
}

#[cfg(not(windows))]
fn offset_seconds(_epoch: i64) -> i64 {
    0
}

/// `t` as a local date, `2026-11-17`.
pub fn date_of(t: SystemTime) -> String {
    LocalTime::at(t).date()
}

/// Kept for callers that think in durations since 1970.
pub fn at_epoch(secs: u64) -> LocalTime {
    LocalTime::at(UNIX_EPOCH + Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar_is_right_across_years_and_leap_days() {
        for (days, date) in [
            (0, (1970, 1, 1)),
            (-1, (1969, 12, 31)),
            (11_016, (2000, 2, 29)),
            (19_782, (2024, 2, 29)),
            (20_774, (2026, 11, 17)),
        ] {
            assert_eq!(civil_from_days(days), date, "{days}");
            assert_eq!(
                days_from_civil(i64::from(date.0), i64::from(date.1), i64::from(date.2)),
                days
            );
        }
    }

    #[test]
    fn a_moment_is_written_with_its_offset() {
        let t = LocalTime {
            year: 2026,
            month: 3,
            day: 9,
            hour: 7,
            minute: 5,
            second: 3,
            offset_minutes: -330,
            epoch: 0,
        };
        assert_eq!(t.date(), "2026-03-09");
        assert_eq!(t.rfc3339(), "2026-03-09T07:05:03-05:30");
    }

    /// The local time is UTC moved by the offset, whatever the time zone of the machine.
    #[test]
    fn local_time_is_utc_moved_by_the_offset() {
        let now = LocalTime::now();
        let back = days_from_civil(
            i64::from(now.year),
            i64::from(now.month),
            i64::from(now.day),
        ) * 86_400
            + i64::from(now.hour * 3600 + now.minute * 60 + now.second)
            - i64::from(now.offset_minutes) * 60;
        assert_eq!(back, now.epoch);
        assert!(now.offset_minutes.abs() <= 14 * 60);
        assert_eq!(at_epoch(0).epoch, 0);
    }
}
