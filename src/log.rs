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
}
