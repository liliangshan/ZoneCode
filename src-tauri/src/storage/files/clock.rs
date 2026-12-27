//! The date and time on this computer's clock, for names that the user reads.
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use time::{Date, Month, PrimitiveDateTime, Time};

fn at(date: (i32, u8, u8), clock: (u8, u8, u8), milli: u16) -> Option<PrimitiveDateTime> {
    let date = Date::from_calendar_date(date.0, Month::try_from(date.1).ok()?, date.2).ok()?;
    // A leap second counts as the last one of the minute.
    let time = Time::from_hms_milli(clock.0, clock.1, clock.2.min(59), milli).ok()?;
    Some(PrimitiveDateTime::new(date, time))
}

#[cfg(target_os = "macos")]
fn local(since: Duration) -> Option<PrimitiveDateTime> {
    let seconds = libc::time_t::try_from(since.as_secs()).ok()?;
    let mut raw = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: both pointers are valid for this call, and the result is read only when it was filled in.
    let raw = unsafe {
        if libc::localtime_r(&seconds, raw.as_mut_ptr()).is_null() {
            return None;
        }
        raw.assume_init()
    };
    let part = |value: i32| u8::try_from(value).ok();
    at(
        (
            raw.tm_year + 1900,
            part(raw.tm_mon + 1)?,
            part(raw.tm_mday)?,
        ),
        (part(raw.tm_hour)?, part(raw.tm_min)?, part(raw.tm_sec)?),
        since.subsec_millis() as u16,
    )
}

#[cfg(windows)]
fn local(_: Duration) -> Option<PrimitiveDateTime> {
    let mut raw = std::mem::MaybeUninit::<windows_sys::Win32::Foundation::SYSTEMTIME>::uninit();
    // SAFETY: GetLocalTime fills in the whole structure and cannot fail.
    let raw = unsafe {
        windows_sys::Win32::System::SystemInformation::GetLocalTime(raw.as_mut_ptr());
        raw.assume_init()
    };
    let part = |value: u16| u8::try_from(value).ok();
    at(
        (i32::from(raw.wYear), part(raw.wMonth)?, part(raw.wDay)?),
        (part(raw.wHour)?, part(raw.wMinute)?, part(raw.wSecond)?),
        raw.wMilliseconds,
    )
}

#[cfg(not(any(target_os = "macos", windows)))]
fn local(_: Duration) -> Option<PrimitiveDateTime> {
    None
}

/// Seconds that the local time is ahead of UTC at a moment, given in seconds since 1970. Windows only tells the
/// one of today.
pub(crate) fn local_offset(at: i64) -> i64 {
    #[cfg(windows)]
    let at = {
        let _ = at;
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |t| t.as_secs() as i64)
    };
    let since = Duration::from_secs(at.max(0) as u64);
    local(since).map_or(0, |local| {
        let ahead = local.assume_utc().unix_timestamp() - since.as_secs() as i64;
        // The clock is read a moment later. Real offsets are whole quarters of an hour.
        (ahead + 450).div_euclid(900) * 900
    })
}

/// UTC when the system does not tell the local time.
pub(super) fn now() -> PrimitiveDateTime {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    local(since).unwrap_or_else(|| {
        let start = PrimitiveDateTime::new(
            Date::from_ordinal_date(1970, 1).expect("valid date"),
            Time::MIDNIGHT,
        );
        start + since
    })
}
