//! Global hotkey registration (manual clean and clipboard history).

use crate::config::HotkeyChord;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};

pub const HOTKEY_ID: i32 = 1;
pub const HOTKEY_LABEL: &str = "Ctrl+Alt+M";
pub const HOTKEY_CLIPBOARD_ID: i32 = 2;
pub const HOTKEY_CLIPBOARD_LABEL: &str = "Ctrl+Alt+V";
pub const HOTKEY_CLIPBOARD_PAUSE_ID: i32 = 3;
pub const HOTKEY_CLIPBOARD_PAUSE_LABEL: &str = "Ctrl+Alt+P";
pub const HOTKEY_NIGHT_PAUSE_ID: i32 = 4;
pub const HOTKEY_NIGHT_PAUSE_LABEL: &str = "Ctrl+Alt+N";

pub fn modifiers(chord: &HotkeyChord) -> HOT_KEY_MODIFIERS {
    let mut flags = MOD_NOREPEAT;
    if chord.ctrl {
        flags |= MOD_CONTROL;
    }
    if chord.alt {
        flags |= MOD_ALT;
    }
    if chord.shift {
        flags |= MOD_SHIFT;
    }
    if chord.win {
        flags |= MOD_WIN;
    }
    flags
}

pub fn register_chord(hwnd: HWND, id: i32, chord: &HotkeyChord) -> Result<(), String> {
    if !chord.is_valid() {
        return Err("유효하지 않은 단축키 조합입니다".to_string());
    }
    unsafe { RegisterHotKey(Some(hwnd), id, modifiers(chord), chord.key) }
        .map_err(|e| e.to_string())
}

pub fn unregister_id(hwnd: HWND, id: i32) -> Result<(), String> {
    unsafe { UnregisterHotKey(Some(hwnd), id) }.map_err(|e| e.to_string())
}

pub fn register(hwnd: HWND, chord: &HotkeyChord) -> Result<(), String> {
    register_chord(hwnd, HOTKEY_ID, chord)
}

pub fn unregister(hwnd: HWND) -> Result<(), String> {
    unregister_id(hwnd, HOTKEY_ID)
}

pub fn register_clipboard(hwnd: HWND, chord: &HotkeyChord) -> Result<(), String> {
    register_chord(hwnd, HOTKEY_CLIPBOARD_ID, chord)
}

pub fn unregister_clipboard(hwnd: HWND) -> Result<(), String> {
    unregister_id(hwnd, HOTKEY_CLIPBOARD_ID)
}

pub fn register_clipboard_pause(hwnd: HWND, chord: &HotkeyChord) -> Result<(), String> {
    register_chord(hwnd, HOTKEY_CLIPBOARD_PAUSE_ID, chord)
}

pub fn unregister_clipboard_pause(hwnd: HWND) -> Result<(), String> {
    unregister_id(hwnd, HOTKEY_CLIPBOARD_PAUSE_ID)
}

pub fn register_night_pause(hwnd: HWND, chord: &HotkeyChord) -> Result<(), String> {
    register_chord(hwnd, HOTKEY_NIGHT_PAUSE_ID, chord)
}

pub fn unregister_night_pause(hwnd: HWND) -> Result<(), String> {
    unregister_id(hwnd, HOTKEY_NIGHT_PAUSE_ID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        DEFAULT_CLEAN_HOTKEY, DEFAULT_CLIPBOARD_HOTKEY, DEFAULT_CLIPBOARD_PAUSE_HOTKEY,
        DEFAULT_NIGHT_PAUSE_HOTKEY,
    };

    #[test]
    fn default_labels_match_registered_hotkeys() {
        assert_eq!(HOTKEY_LABEL, "Ctrl+Alt+M");
        assert_eq!(HOTKEY_ID, 1);
        assert_eq!(HOTKEY_CLIPBOARD_LABEL, "Ctrl+Alt+V");
        assert_eq!(HOTKEY_CLIPBOARD_ID, 2);
        assert_eq!(HOTKEY_CLIPBOARD_PAUSE_LABEL, "Ctrl+Alt+P");
        assert_eq!(HOTKEY_CLIPBOARD_PAUSE_ID, 3);
        assert_eq!(HOTKEY_NIGHT_PAUSE_LABEL, "Ctrl+Alt+N");
        assert_eq!(HOTKEY_NIGHT_PAUSE_ID, 4);
        assert_eq!(DEFAULT_CLEAN_HOTKEY.label(), HOTKEY_LABEL);
        assert_eq!(DEFAULT_CLIPBOARD_HOTKEY.label(), HOTKEY_CLIPBOARD_LABEL);
        assert_eq!(
            DEFAULT_CLIPBOARD_PAUSE_HOTKEY.label(),
            HOTKEY_CLIPBOARD_PAUSE_LABEL
        );
        assert_eq!(DEFAULT_NIGHT_PAUSE_HOTKEY.label(), HOTKEY_NIGHT_PAUSE_LABEL);
        let ids = [
            HOTKEY_ID,
            HOTKEY_CLIPBOARD_ID,
            HOTKEY_CLIPBOARD_PAUSE_ID,
            HOTKEY_NIGHT_PAUSE_ID,
        ];
        for (i, a) in ids.iter().enumerate() {
            assert!(ids.iter().skip(i + 1).all(|b| a != b));
        }
    }

    #[test]
    fn modifiers_map_chord_flags_with_no_repeat() {
        let all = HotkeyChord {
            ctrl: true,
            alt: true,
            shift: true,
            win: true,
            key: b'K' as u32,
        };
        assert_eq!(
            modifiers(&all),
            MOD_NOREPEAT | MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN
        );
        let alt_f4 = HotkeyChord {
            ctrl: false,
            alt: true,
            shift: false,
            win: false,
            key: 0x73,
        };
        assert_eq!(modifiers(&alt_f4), MOD_NOREPEAT | MOD_ALT);
    }

    #[test]
    fn invalid_chords_are_rejected_before_registering() {
        let no_modifier = HotkeyChord {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: b'K' as u32,
        };
        let shift_only = HotkeyChord {
            shift: true,
            ..no_modifier
        };
        let bad_key = HotkeyChord {
            ctrl: true,
            alt: false,
            shift: false,
            win: false,
            key: 0x20,
        };
        assert!(register_chord(HWND::default(), 9, &no_modifier).is_err());
        assert!(register_chord(HWND::default(), 9, &shift_only).is_err());
        assert!(register_chord(HWND::default(), 9, &bad_key).is_err());
    }
}
