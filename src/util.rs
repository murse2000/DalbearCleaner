//! Small pure helpers shared across the app.

pub const MIB: u64 = 1024 * 1024;
pub const GIB: u64 = 1024 * MIB;

/// NUL-terminated UTF-16 string for Win32 `W` APIs.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Format an integer with comma thousands separators: 1234567 -> "1,234,567".
pub fn format_int(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// "4,659 MB"
pub fn format_mb(mb: u64) -> String {
    format!("{} MB", format_int(mb))
}

/// Format a byte count as whole megabytes: 4_886_528 -> 5 -> "5 MB".
pub fn format_bytes_as_mb(bytes: u64) -> String {
    format_mb(bytes / MIB)
}

/// One decimal percentage: 14.285 -> "14.3%".
pub fn format_percent(pct: f64) -> String {
    let pct = if pct.is_finite() {
        pct.clamp(0.0, 100.0)
    } else {
        0.0
    };
    format!("{pct:.1}%")
}

/// Human readable freed amount: "0 MB", "512 KB", "128 MB", "1.2 GB".
pub fn format_freed(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{} MB", format_int(bytes / MIB))
    } else if bytes > 0 {
        format!("{} KB", format_int(bytes / 1024))
    } else {
        "0 MB".to_string()
    }
}

/// "1.2 GB 확보"
pub fn format_freed_phrase(bytes: u64) -> String {
    format!("{} 확보", format_freed(bytes))
}

/// Current local time as "HH:MM:SS".
pub fn local_time_hms() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond)
}

/// Current local time as minutes since midnight (including seconds).
pub fn local_minutes_of_day() -> f64 {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    st.wHour as f64 * 60.0 + st.wMinute as f64 + st.wSecond as f64 / 60.0
}

/// Current local time as "YYYY-MM-DD HH:MM".
pub fn local_datetime() -> String {
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
    )
}

/// Seconds since the Unix epoch, or 0 if the clock is before the epoch.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_thousands_separators() {
        assert_eq!(format_int(0), "0");
        assert_eq!(format_int(999), "999");
        assert_eq!(format_int(1000), "1,000");
        assert_eq!(format_int(32612), "32,612");
        assert_eq!(format_int(1234567), "1,234,567");
    }

    #[test]
    fn formats_megabytes() {
        assert_eq!(format_mb(4659), "4,659 MB");
        assert_eq!(format_bytes_as_mb(5 * MIB), "5 MB");
        assert_eq!(format_bytes_as_mb(MIB - 1), "0 MB");
    }

    #[test]
    fn formats_percent_with_one_decimal() {
        assert_eq!(format_percent(14.285), "14.3%");
        assert_eq!(format_percent(0.0), "0.0%");
        assert_eq!(format_percent(100.0), "100.0%");
        assert_eq!(format_percent(f64::NAN), "0.0%");
    }

    #[test]
    fn formats_freed_amounts() {
        assert_eq!(format_freed(0), "0 MB");
        assert_eq!(format_freed(512 * 1024), "512 KB");
        assert_eq!(format_freed(128 * MIB), "128 MB");
        assert_eq!(format_freed(1258291 * 1024), "1.2 GB");
        assert_eq!(format_freed_phrase(1258291 * 1024), "1.2 GB 확보");
    }

    #[test]
    fn local_datetime_has_expected_shape() {
        let dt = local_datetime();
        let bytes = dt.as_bytes();
        assert_eq!(bytes.len(), 16, "{dt}");
        assert_eq!(bytes[4], b'-');
        assert_eq!(bytes[7], b'-');
        assert_eq!(bytes[10], b' ');
        assert_eq!(bytes[13], b':');
        for (i, b) in bytes.iter().enumerate() {
            if !matches!(i, 4 | 7 | 10 | 13) {
                assert!(b.is_ascii_digit(), "unexpected byte at {i}: {dt}");
            }
        }
    }

    #[test]
    fn local_minutes_of_day_is_in_range() {
        let m = local_minutes_of_day();
        assert!(m.is_finite() && (0.0..1440.0).contains(&m), "{m}");
    }

    #[test]
    fn wide_is_nul_terminated() {
        let w = wide("AB");
        assert_eq!(w, vec![65, 66, 0]);
    }
}
