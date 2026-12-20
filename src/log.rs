//! Tiny append-only file logger with one rotation step.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

const MAX_LOG_BYTES: u64 = 512 * 1024;
static LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn log_path() -> PathBuf {
    crate::config::data_dir().join("logs").join("app.log")
}

pub fn format_line(level: &str, date: &str, time: &str, message: &str) -> String {
    format!("[{date} {time}] [{level}] {message}\r\n")
}

fn timestamp() -> (String, String) {
    let st = unsafe { GetLocalTime() };
    (
        format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay),
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
        ),
    )
}

fn write_line(level: &str, message: &str) {
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = rotate_if_needed(&path);
    let (date, time) = timestamp();
    let line = format_line(level, &date, &time, message);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(line.as_bytes());
    }
}

fn rotate_if_needed(path: &PathBuf) -> std::io::Result<()> {
    let len = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if len >= MAX_LOG_BYTES {
        let old = path.with_extension("log.old");
        let _ = fs::remove_file(&old);
        fs::rename(path, old)?;
    }
    Ok(())
}

/// Read at most the last `max_bytes` of a log file as UTF-8 text, starting at
/// a line boundary when the file was truncated.
pub fn read_tail(path: &std::path::Path, max_bytes: usize) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let truncated = bytes.len() > max_bytes;
    let mut slice = if truncated {
        &bytes[bytes.len() - max_bytes..]
    } else {
        &bytes[..]
    };
    // Drop UTF-8 continuation bytes so slicing starts on a character boundary.
    while let Some((&first, rest)) = slice.split_first() {
        if (first & 0xC0) == 0x80 {
            slice = rest;
        } else {
            break;
        }
    }
    if truncated && let Some(pos) = slice.iter().position(|&b| b == b'\n') {
        slice = &slice[pos + 1..];
    }
    String::from_utf8_lossy(slice).into_owned()
}

pub fn info(message: &str) {
    write_line("INFO", message);
}

pub fn warn(message: &str) {
    write_line("WARN", message);
}

pub fn error(message: &str) {
    write_line("ERROR", message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_log_line() {
        assert_eq!(
            format_line("INFO", "2026-12-16", "14:03:09.123", "hello"),
            "[2026-12-16 14:03:09.123] [INFO] hello\r\n"
        );
    }

    #[test]
    fn read_tail_returns_full_or_truncated_aligned_text() {
        let dir = std::env::temp_dir().join(format!("dalbear-logtail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.log");
        std::fs::write(&path, "line1\nline2\nline3\n").unwrap();
        assert_eq!(read_tail(&path, 1024), "line1\nline2\nline3\n");
        assert_eq!(read_tail(&path, 8), "line3\n");
        assert_eq!(read_tail(&dir.join("missing.log"), 64), "");

        // Korean text must stay on a UTF-8 character boundary when truncated.
        let korean = "첫줄\n한글둘째줄\n마지막\n";
        std::fs::write(&path, korean).unwrap();
        let tail = read_tail(&path, 14);
        assert!(!tail.contains('\u{FFFD}'), "{tail}");
        assert!(korean.ends_with(&tail) || tail.is_empty(), "{tail}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
