//! Win32 clipboard reading/writing used by the clipboard history feature.

use crate::clipboard_history::{ClipKind, MAX_FILES, MAX_ITEM_CHARS};
use std::mem::size_of;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND, POINT};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_CONTROL, VK_V,
};
use windows::Win32::UI::Shell::{DROPFILES, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow,
};
use windows::core::{BOOL, PWSTR, w};

const OPEN_ATTEMPTS: u32 = 8;
const OPEN_RETRY_MS: u64 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardPayload {
    Text(String),
    Files(Vec<String>),
    Image(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Payload(ClipboardPayload),
    Empty,
    Excluded,
}

struct ClipboardGuard;

impl ClipboardGuard {
    fn open(hwnd: HWND) -> Option<Self> {
        let owner = if hwnd.0.is_null() { None } else { Some(hwnd) };
        for attempt in 0..OPEN_ATTEMPTS {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Self);
            }
            if attempt + 1 < OPEN_ATTEMPTS {
                std::thread::sleep(Duration::from_millis(OPEN_RETRY_MS));
            }
        }
        None
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn unicode_text_format() -> u32 {
    CF_UNICODETEXT.0 as u32
}

fn hdrop_format() -> u32 {
    CF_HDROP.0 as u32
}

fn dib_format() -> u32 {
    CF_DIB.0 as u32
}

fn dibv5_format() -> u32 {
    CF_DIBV5.0 as u32
}

/// Read the current clipboard payload. Passwords and other content excluded by
/// password managers or Windows clipboard history are reported as `Excluded`.
pub fn read(hwnd: HWND) -> ReadOutcome {
    let Some(_guard) = ClipboardGuard::open(hwnd) else {
        return ReadOutcome::Empty;
    };
    if excluded_by_formats() {
        return ReadOutcome::Excluded;
    }
    if unsafe { IsClipboardFormatAvailable(unicode_text_format()) }.is_ok()
        && let Some(text) = read_text()
        && !text.trim().is_empty()
    {
        return ReadOutcome::Payload(ClipboardPayload::Text(text));
    }
    if unsafe { IsClipboardFormatAvailable(hdrop_format()) }.is_ok() {
        let files = read_files();
        if !files.is_empty() {
            return ReadOutcome::Payload(ClipboardPayload::Files(files));
        }
    }
    if (unsafe { IsClipboardFormatAvailable(dib_format()) }.is_ok()
        || unsafe { IsClipboardFormatAvailable(dibv5_format()) }.is_ok())
        && let Some(dib) = read_dib()
    {
        return ReadOutcome::Payload(ClipboardPayload::Image(dib));
    }
    ReadOutcome::Empty
}

fn excluded_by_formats() -> bool {
    unsafe {
        let exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if exclude != 0 && IsClipboardFormatAvailable(exclude).is_ok() {
            return true;
        }
        let ignore = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
        if ignore != 0 && IsClipboardFormatAvailable(ignore).is_ok() {
            return true;
        }
        let can_include = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if can_include != 0
            && IsClipboardFormatAvailable(can_include).is_ok()
            && let Ok(handle) = GetClipboardData(can_include)
            && !handle.0.is_null()
            && let Some(value) = with_global_bytes(HANDLE(handle.0), |bytes| {
                bytes
                    .get(0..4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .unwrap_or(0)
            })
            && value == 0
        {
            return true;
        }
    }
    false
}

fn read_text() -> Option<String> {
    let handle = unsafe { GetClipboardData(unicode_text_format()) }.ok()?;
    if handle.0.is_null() {
        return None;
    }
    let hglobal = HGLOBAL(handle.0);
    let max_units = unsafe { GlobalSize(hglobal) } / 2;
    let max_units = max_units.min(MAX_ITEM_CHARS + 1);
    with_global_bytes(HANDLE(handle.0), |bytes| {
        let units = bytes.len() / 2;
        let units = units.min(max_units);
        let ptr = bytes.as_ptr() as *const u16;
        let slice = unsafe { std::slice::from_raw_parts(ptr, units) };
        let end = slice.iter().position(|&u| u == 0).unwrap_or(slice.len());
        String::from_utf16_lossy(&slice[..end])
    })
}

fn read_files() -> Vec<String> {
    let Ok(handle) = (unsafe { GetClipboardData(hdrop_format()) }) else {
        return Vec::new();
    };
    if handle.0.is_null() {
        return Vec::new();
    }
    let hdrop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
    let mut files = Vec::new();
    for index in 0..count.min(MAX_FILES as u32) {
        let len = unsafe { DragQueryFileW(hdrop, index, None) };
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = unsafe { DragQueryFileW(hdrop, index, Some(&mut buf)) };
        if copied == 0 {
            continue;
        }
        let path = String::from_utf16_lossy(&buf[..copied as usize]);
        if !path.is_empty() {
            files.push(path);
        }
    }
    files
}

fn read_dib() -> Option<Vec<u8>> {
    for format in [dib_format(), dibv5_format()] {
        if unsafe { IsClipboardFormatAvailable(format) }.is_err() {
            continue;
        }
        let Ok(handle) = (unsafe { GetClipboardData(format) }) else {
            continue;
        };
        if handle.0.is_null() {
            continue;
        }
        let size = unsafe { GlobalSize(HGLOBAL(handle.0)) };
        if size == 0 || size > crate::clipboard_image::MAX_CAPTURE_DIB_BYTES {
            continue;
        }
        if let Some(bytes) = with_global_bytes(HANDLE(handle.0), |b| b.to_vec())
            && !bytes.is_empty()
        {
            return Some(bytes);
        }
    }
    None
}

fn with_global_bytes<T>(handle: HANDLE, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
    let hglobal = HGLOBAL(handle.0);
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() {
        return None;
    }
    let len = unsafe { GlobalSize(hglobal) };
    let result = if len == 0 {
        None
    } else {
        Some(f(unsafe { std::slice::from_raw_parts(ptr, len) }))
    };
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    result
}

fn alloc_global(bytes: usize) -> Result<HGLOBAL, String> {
    unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }
        .map_err(|e| format!("클립보드 메모리 할당 실패: {e}"))
}

fn free_global(hglobal: HGLOBAL) {
    unsafe {
        let _ = GlobalFree(Some(hglobal));
    }
}

pub fn write_text(hwnd: HWND, text: &str) -> Result<u32, String> {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = units.len() * size_of::<u16>();
    let guard =
        ClipboardGuard::open(hwnd).ok_or_else(|| "클립보드를 열지 못했습니다".to_string())?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("클립보드 비우기 실패: {e}"))?;
        let hglobal = alloc_global(byte_len)?;
        let ptr = GlobalLock(hglobal) as *mut u16;
        if ptr.is_null() {
            free_global(hglobal);
            return Err("클립보드 메모리 잠금 실패".to_string());
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), ptr, units.len());
        let _ = GlobalUnlock(hglobal);
        if let Err(err) = SetClipboardData(unicode_text_format(), Some(HANDLE(hglobal.0))) {
            free_global(hglobal);
            return Err(format!("클립보드 쓰기 실패: {err}"));
        }
    }
    drop(guard);
    Ok(unsafe { GetClipboardSequenceNumber() })
}

pub fn write_files(hwnd: HWND, files: &[String]) -> Result<u32, String> {
    if files.is_empty() {
        return Err("복사할 파일이 없습니다".to_string());
    }
    let mut units: Vec<u16> = Vec::new();
    for file in files {
        units.extend(file.encode_utf16());
        units.push(0);
    }
    units.push(0);
    let header = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    let header_bytes = size_of::<DROPFILES>();
    let data_bytes = units.len() * size_of::<u16>();
    let guard =
        ClipboardGuard::open(hwnd).ok_or_else(|| "클립보드를 열지 못했습니다".to_string())?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("클립보드 비우기 실패: {e}"))?;
        let hglobal = alloc_global(header_bytes + data_bytes)?;
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            free_global(hglobal);
            return Err("클립보드 메모리 잠금 실패".to_string());
        }
        std::ptr::copy_nonoverlapping(&header as *const DROPFILES as *const u8, ptr, header_bytes);
        std::ptr::copy_nonoverlapping(
            units.as_ptr() as *const u8,
            ptr.add(header_bytes),
            data_bytes,
        );
        let _ = GlobalUnlock(hglobal);
        if let Err(err) = SetClipboardData(hdrop_format(), Some(HANDLE(hglobal.0))) {
            free_global(hglobal);
            return Err(format!("클립보드 파일 쓰기 실패: {err}"));
        }
    }
    drop(guard);
    Ok(unsafe { GetClipboardSequenceNumber() })
}

pub fn write_dib(hwnd: HWND, dib: &[u8]) -> Result<u32, String> {
    if dib.len() < 40 {
        return Err("DIB 데이터가 너무 짧습니다".to_string());
    }
    let guard =
        ClipboardGuard::open(hwnd).ok_or_else(|| "클립보드를 열지 못했습니다".to_string())?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("클립보드 비우기 실패: {e}"))?;
        let hglobal = alloc_global(dib.len())?;
        let ptr = GlobalLock(hglobal) as *mut u8;
        if ptr.is_null() {
            free_global(hglobal);
            return Err("클립보드 메모리 잠금 실패".to_string());
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr, dib.len());
        let _ = GlobalUnlock(hglobal);
        if let Err(err) = SetClipboardData(dib_format(), Some(HANDLE(hglobal.0))) {
            free_global(hglobal);
            return Err(format!("클립보드 이미지 쓰기 실패: {err}"));
        }
    }
    drop(guard);
    Ok(unsafe { GetClipboardSequenceNumber() })
}

pub fn write_item(hwnd: HWND, kind: ClipKind, text: &str, files: &[String]) -> Result<u32, String> {
    if kind == ClipKind::Files {
        write_files(hwnd, files)
    } else {
        write_text(hwnd, text)
    }
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(if up { KEYEVENTF_KEYUP.0 } else { 0 }),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Send Ctrl+V to the foreground window.
pub fn send_ctrl_v() -> Result<(), String> {
    let inputs = [
        key_input(VK_CONTROL, false),
        key_input(VK_V, false),
        key_input(VK_V, true),
        key_input(VK_CONTROL, true),
    ];
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(format!("키 입력 전송 실패 ({sent}/4)"))
    }
}

/// Bring `target` to the foreground, then send Ctrl+V.
pub fn focus_and_paste(target: HWND) -> Result<(), String> {
    unsafe {
        let _ = SetForegroundWindow(target);
    }
    std::thread::sleep(Duration::from_millis(70));
    send_ctrl_v()
}

pub fn process_name_from_path(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase()
}

pub fn excluded_match(excluded: &[String], process_name: &str) -> bool {
    excluded
        .iter()
        .any(|item| item.eq_ignore_ascii_case(process_name))
}

/// Lowercase executable name of the current foreground window process.
pub fn foreground_process_name() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(process_name_from_path(&path))
    }
}

/// True when the foreground process is in the user's excluded-app list.
pub fn is_excluded_process(excluded: &[String]) -> bool {
    if excluded.is_empty() {
        return false;
    }
    foreground_process_name()
        .map(|name| excluded_match(excluded, &name))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_the_standard_clipboard_ids() {
        assert_eq!(unicode_text_format(), 13);
        assert_eq!(hdrop_format(), 15);
        assert_eq!(dib_format(), 8);
        assert_eq!(dibv5_format(), 17);
    }

    #[test]
    fn process_names_match_excluded_list() {
        assert_eq!(
            process_name_from_path(r"C:\Program Files\Bank\BankApp.EXE"),
            "bankapp.exe"
        );
        let excluded = vec!["bankapp.exe".to_string(), "chrome.exe".to_string()];
        assert!(excluded_match(&excluded, "bankapp.exe"));
        assert!(excluded_match(&excluded, "BANKAPP.EXE"));
        assert!(!excluded_match(&excluded, "notepad.exe"));
        assert!(!excluded_match(&[], "bankapp.exe"));
    }
}
