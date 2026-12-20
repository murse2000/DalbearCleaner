//! Low-level Win32 control helpers.

use super::*;

use windows::Win32::UI::WindowsAndMessaging::{ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN};

pub(super) fn current_hinstance() -> HINSTANCE {
    unsafe {
        GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    }
}

pub(super) fn make_font(px: i32, weight: i32, dpi: u32) -> HFONT {
    let height = -scale_logical(px, dpi);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Malgun Gothic"),
        )
    }
}

pub(super) unsafe fn create_control(
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    id: usize,
    hinst: HINSTANCE,
) -> HWND {
    let text_w = wide(text);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(text_w.as_ptr()),
            style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(id as *mut c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    }
}

pub(super) fn make_label(parent: HWND, text: &str, flags: STATIC_STYLES, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE((SS_LEFT.0 | flags.0) | SS_NOPREFIX.0);
    unsafe { create_control(parent, w!("STATIC"), text, style, 0, hinst) }
}

pub(super) fn make_checkbox(parent: HWND, text: &str, id: usize, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
    unsafe { create_control(parent, w!("BUTTON"), text, style, id, hinst) }
}

pub(super) fn make_group(parent: HWND, text: &str, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32);
    unsafe { create_control(parent, w!("BUTTON"), text, style, 0, hinst) }
}

pub(super) fn make_button(
    parent: HWND,
    text: &str,
    id: usize,
    hinst: HINSTANCE,
    owner_draw: bool,
) -> HWND {
    let kind = if owner_draw {
        BS_OWNERDRAW
    } else {
        BS_PUSHBUTTON
    };
    let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(kind as u32);
    unsafe { create_control(parent, w!("BUTTON"), text, style, id, hinst) }
}

pub(super) fn make_edit(parent: HWND, text: &str, id: usize, hinst: HINSTANCE) -> HWND {
    let style =
        WS_CHILD | WS_VISIBLE | WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
    unsafe { create_control(parent, w!("EDIT"), text, style, id, hinst) }
}

pub(super) fn make_multiline_edit(parent: HWND, text: &str, id: usize, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD
        | WS_VISIBLE
        | WS_BORDER
        | WS_VSCROLL
        | WS_TABSTOP
        | WINDOW_STYLE(ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32);
    unsafe { create_control(parent, w!("EDIT"), text, style, id, hinst) }
}

pub(super) fn make_combo(parent: HWND, id: usize, items: &[String], hinst: HINSTANCE) -> HWND {
    let style =
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32);
    let combo = unsafe { create_control(parent, w!("COMBOBOX"), "", style, id, hinst) };
    unsafe {
        for item in items {
            let item_w = wide(item);
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(item_w.as_ptr() as isize)),
            );
        }
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(0)), None);
    }
    combo
}

pub(super) unsafe fn set_font(hwnd: HWND, font: HFONT) {
    if hwnd.0.is_null() || font.0.is_null() {
        return;
    }
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

pub fn set_text(hwnd: HWND, text: &str) {
    if hwnd.0.is_null() {
        return;
    }
    let text_w = wide(text);
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(text_w.as_ptr()));
    }
}

pub(super) fn get_text(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

pub fn set_check(hwnd: HWND, checked: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let state = if checked {
        BST_CHECKED.0 as usize
    } else {
        BST_UNCHECKED.0 as usize
    };
    unsafe {
        SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(state)), None);
    }
}

pub fn is_checked(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let state = unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None).0 as u32 };
    state == BST_CHECKED.0
}

pub fn enable_window(hwnd: HWND, enabled: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = EnableWindow(hwnd, enabled);
    }
}

pub fn set_combo_by_value(combo: HWND, options: &[u32], value: u32) {
    if combo.0.is_null() {
        return;
    }
    let index = options.iter().position(|&v| v == value).unwrap_or(0);
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
    }
}

pub fn combo_selected_value(combo: HWND, options: &[u32]) -> Option<u32> {
    if combo.0.is_null() {
        return None;
    }
    let index = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None).0 };
    if index < 0 || index as usize >= options.len() {
        None
    } else {
        Some(options[index as usize])
    }
}

/// Move keyboard focus to the next/previous visible, enabled `WS_TABSTOP`
/// child in z-order (the same order dialog navigation uses).
pub fn focus_next_control(parent: HWND, forward: bool) -> bool {
    unsafe {
        let focused = GetFocus();
        let mut controls: Vec<HWND> = Vec::new();
        let mut child = GetWindow(parent, GW_CHILD);
        while let Ok(hwnd) = child {
            if !hwnd.0.is_null()
                && IsWindowVisible(hwnd).as_bool()
                && IsWindowEnabled(hwnd).as_bool()
            {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                if style & WS_TABSTOP.0 != 0 {
                    controls.push(hwnd);
                }
            }
            child = GetWindow(hwnd, GW_HWNDNEXT);
        }
        if controls.is_empty() {
            return false;
        }
        let index = controls.iter().position(|&h| h == focused);
        let target = match (index, forward) {
            (None, true) => controls[0],
            (None, false) => controls[controls.len() - 1],
            (Some(i), true) => controls[(i + 1) % controls.len()],
            (Some(i), false) => controls[(i + controls.len() - 1) % controls.len()],
        };
        SetFocus(Some(target)).is_ok()
    }
}

pub(super) fn show_control(hwnd: HWND, visible: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
    }
}

pub(super) fn place_rect(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, dpi: u32) {
    move_control(hwnd, x, y, width, height, dpi);
}

pub(super) fn move_control(
    hwnd: HWND,
    x: i32,
    y: i32,
    width_logical: i32,
    height_logical: i32,
    dpi: u32,
) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = MoveWindow(
            hwnd,
            scale_logical(x, dpi),
            scale_logical(y, dpi),
            scale_logical(width_logical, dpi),
            scale_logical(height_logical, dpi),
            true,
        );
    }
}
