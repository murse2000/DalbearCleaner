//! Global hotkeys: `Ctrl+Alt+M` triggers a manual clean, `Ctrl+Alt+V` opens
//! the clipboard history window.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, RegisterHotKey, UnregisterHotKey,
};

pub const HOTKEY_ID: i32 = 1;
pub const HOTKEY_LABEL: &str = "Ctrl+Alt+M";
pub const HOTKEY_CLIPBOARD_ID: i32 = 2;
pub const HOTKEY_CLIPBOARD_LABEL: &str = "Ctrl+Alt+V";

pub fn register(hwnd: HWND) -> Result<(), String> {
    unsafe { RegisterHotKey(Some(hwnd), HOTKEY_ID, MOD_CONTROL | MOD_ALT, 'M' as u32) }
        .map_err(|e| e.to_string())
}

pub fn unregister(hwnd: HWND) -> Result<(), String> {
    unsafe { UnregisterHotKey(Some(hwnd), HOTKEY_ID) }.map_err(|e| e.to_string())
}

pub fn register_clipboard(hwnd: HWND) -> Result<(), String> {
    unsafe {
        RegisterHotKey(
            Some(hwnd),
            HOTKEY_CLIPBOARD_ID,
            MOD_CONTROL | MOD_ALT,
            'V' as u32,
        )
    }
    .map_err(|e| e.to_string())
}

pub fn unregister_clipboard(hwnd: HWND) -> Result<(), String> {
    unsafe { UnregisterHotKey(Some(hwnd), HOTKEY_CLIPBOARD_ID) }.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_label_is_ctrl_alt_m() {
        assert_eq!(HOTKEY_LABEL, "Ctrl+Alt+M");
        assert_eq!(HOTKEY_ID, 1);
    }

    #[test]
    fn clipboard_hotkey_label_and_id_are_distinct() {
        assert_eq!(HOTKEY_CLIPBOARD_LABEL, "Ctrl+Alt+V");
        assert_eq!(HOTKEY_CLIPBOARD_ID, 2);
        assert_ne!(HOTKEY_ID, HOTKEY_CLIPBOARD_ID);
    }
}
