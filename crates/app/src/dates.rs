//! Days as `yyyy-MM-dd`, in local time, and what the date picker makes of them.
use velosonic_core::smart::parse_date;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};
use windows_reactor::DateTime;

fn text(time: &SYSTEMTIME) -> String {
    format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay)
}

/// The time as servers write it, in UTC.
pub fn now_utc() -> String {
    let time = unsafe { GetSystemTime() };
    let day = text(&time);
    format!(
        "{day}T{:02}:{:02}:{:02}Z",
        time.wHour, time.wMinute, time.wSecond
    )
}

pub fn today() -> String {
    text(&unsafe { GetLocalTime() })
}

/// Local noon, which stays on the right day whatever the clock does.
pub fn to_picker(date: &str) -> Option<DateTime> {
    let (year, month, day) = parse_date(date)?;
    let time = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        wHour: 12,
        ..Default::default()
    };
    let mut utc = SYSTEMTIME::default();
    let mut file = FILETIME::default();
    unsafe {
        TzSpecificLocalTimeToSystemTime(None, &time, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut file).ok()?;
    }
    let ticks = i64::from(file.dwHighDateTime) << 32 | i64::from(file.dwLowDateTime);
    Some(DateTime::from_ticks(ticks))
}

pub fn from_picker(date: DateTime) -> Option<String> {
    let ticks = date.universal_time;
    let file = FILETIME {
        dwHighDateTime: (ticks >> 32) as u32,
        dwLowDateTime: ticks as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(text(&local))
}

const UNIX_EPOCH_MILLIS: i64 = 11_644_473_600_000;

pub fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Local noon of a day, in milliseconds since 1970.
pub fn noon_millis(date: &str) -> Option<i64> {
    Some(to_picker(date)?.universal_time / 10_000 - UNIX_EPOCH_MILLIS)
}

fn from_millis(millis: i64) -> DateTime {
    DateTime::from_ticks((millis + UNIX_EPOCH_MILLIS) * 10_000)
}

/// The day so many days from now.
pub fn in_days(days: i64) -> String {
    from_picker(from_millis(now_millis() + days * 24 * 60 * 60 * 1000)).unwrap_or_else(today)
}

fn formatted(template: &str, millis: i64) -> String {
    use windows::Globalization::DateTimeFormatting::DateTimeFormatter;
    let time = windows::Foundation::DateTime {
        UniversalTime: from_millis(millis).universal_time,
    };
    DateTimeFormatter::CreateDateTimeFormatter(&template.into())
        .and_then(|f| f.Format(time))
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// A day the way Windows is set to write it.
pub fn day_text(millis: i64) -> String {
    formatted("shortdate", millis)
}

pub fn moment_text(millis: i64) -> String {
    formatted("shortdate shorttime", millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_survive_the_picker() {
        for day in ["2024-02-29", "2026-07-01", "2026-12-31", "1999-01-01"] {
            assert_eq!(to_picker(day).and_then(from_picker).as_deref(), Some(day));
        }
        assert_eq!(to_picker("2023-02-30"), None);
        assert!(parse_date(&today()).is_some());
        assert_eq!(in_days(0), today());
        let noon = noon_millis(&today()).unwrap();
        assert!((noon - now_millis()).abs() <= 13 * 60 * 60 * 1000);
        assert!(!day_text(noon).is_empty());
    }
}
