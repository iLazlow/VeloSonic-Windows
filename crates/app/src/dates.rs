//! Days as `yyyy-MM-dd`, in local time, and what the date picker makes of them.
use velosonic_core::smart::parse_date;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    TzSpecificLocalTimeToSystemTime,
};
use windows_reactor::DateTime;

fn text(time: &SYSTEMTIME) -> String {
    format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay)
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
    }
}
