//! The clock on the wall, for days that begin at midnight here.
use ferrum_contract::{DAY, day_number};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

/// Seconds since 1970 in local time.
pub fn local() -> i64 {
    let mut now = SYSTEMTIME::default();
    // SAFETY: The output is a live local.
    unsafe { GetLocalTime(&mut now) };
    day_number(now.wYear.into(), now.wMonth.into(), now.wDay.into()) * DAY
        + i64::from(now.wHour) * 3600
        + i64::from(now.wMinute) * 60
        + i64::from(now.wSecond)
}
