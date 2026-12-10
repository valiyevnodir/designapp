//! The local date and time as text ("2026-12-08 14:30"), for the page
//! information line of Export for print (Step 18b).

/// Now, in the computer's own time zone: "YYYY-MM-DD HH:MM".
pub fn local_now() -> String {
    let (y, mo, d, h, mi) = local_parts();
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

#[cfg(unix)]
fn local_parts() -> (i32, u32, u32, u32, u32) {
    // SAFETY: `time` and `localtime_r` only write into the struct given.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return utc_parts();
        }
        (tm.tm_year + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32)
    }
}

#[cfg(windows)]
fn local_parts() -> (i32, u32, u32, u32, u32) {
    // SAFETY: GetLocalTime only fills the struct given.
    unsafe {
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        (t.wYear as i32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32)
    }
}

#[cfg(not(any(unix, windows)))]
fn local_parts() -> (i32, u32, u32, u32, u32) {
    utc_parts()
}

/// Universal time from the system clock (when the local time is unknown).
#[allow(dead_code)]
fn utc_parts() -> (i32, u32, u32, u32, u32) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32;
    (y, m, d, (rest / 3600) as u32, ((rest % 3600) / 60) as u32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_time_reads_like_a_date() {
        let t = super::local_now();
        assert_eq!(t.len(), 16, "{t}");
        assert_eq!(&t[4..5], "-");
        let (y, m, d, _, _) = super::utc_parts();
        assert!(y >= 2026 && (1..=12).contains(&m) && (1..=31).contains(&d));
    }
}
