//! Modal picker that lists running applications (process names) so the user
//! can add one to the clipboard exclusion list.

use super::*;
use crate::clipboard::process_name_from_path;
use crate::theme;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DEFAULT_GUI_FONT, DeleteObject, GetStockObject, HBRUSH, HDC, HGDIOBJ,
    SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::SystemServices::SS_LEFT;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EnumWindows, GWLP_USERDATA, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsDialogMessageW, IsWindow, IsWindowVisible,
    LB_ADDSTRING, LB_GETCURSEL, LB_GETTEXT, LB_GETTEXTLEN, LBN_DBLCLK, LBS_NOINTEGRALHEIGHT,
    LBS_NOTIFY, MSG, PostMessageW, PostQuitMessage, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_KEYDOWN, WM_NCCREATE, WM_SETFONT, WS_BORDER, WS_CAPTION, WS_CHILD, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

const ID_LIST: usize = 861;
const ID_ADD: usize = 862;
const ID_CANCEL: usize = 863;
const LOGICAL_W: i32 = 320;
const LOGICAL_H: i32 = 360;

struct PickerState {
    hwnd: HWND,
    list: HWND,
    apps: Vec<String>,
    result: Option<String>,
    done: bool,
    brush: HBRUSH,
}

fn window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0)
}

struct EnumCtx {
    apps: Vec<String>,
    own: String,
}

unsafe extern "system" fn enum_app_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) <= 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return BOOL(1);
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return BOOL(1);
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if result.is_err() || len == 0 {
            return BOOL(1);
        }
        let name = process_name_from_path(&String::from_utf16_lossy(&buf[..len as usize]));
        if !name.is_empty() && name != ctx.own && !ctx.apps.contains(&name) {
            ctx.apps.push(name);
        }
        BOOL(1)
    }
}

fn collect_running_apps() -> Vec<String> {
    let own = std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
        })
        .unwrap_or_default();
    let mut ctx = EnumCtx {
        apps: Vec::new(),
        own,
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_app_windows),
            LPARAM(&mut ctx as *mut EnumCtx as isize),
        );
    }
    ctx.apps.sort();
    ctx.apps
}

fn create_controls(state: &mut PickerState) {
    let hinst = current_hinstance();
    let parent = state.hwnd;
    let hint = make_label(
        parent,
        "기록에서 제외할 실행 중인 앱을 선택하세요.",
        SS_LEFT,
        hinst,
    );
    let list = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("LISTBOX"),
            PCWSTR::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_BORDER
                | WS_VSCROLL
                | WS_TABSTOP
                | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(ID_LIST as *mut c_void)),
            Some(hinst),
            None,
        )
    }
    .unwrap_or_default();
    state.list = list;
    for app in &state.apps {
        let text = wide(app);
        unsafe {
            SendMessageW(
                list,
                LB_ADDSTRING,
                None,
                Some(LPARAM(text.as_ptr() as isize)),
            );
        }
    }
    let btn_add = make_button(parent, "추가", ID_ADD, hinst, false);
    let btn_cancel = make_button(parent, "취소", ID_CANCEL, hinst, false);
    let dpi = get_dpi(parent);
    place_rect(hint, 12, 10, 296, 16, dpi);
    place_rect(list, 12, 32, 296, 270, dpi);
    place_rect(btn_add, 176, 314, 64, 26, dpi);
    place_rect(btn_cancel, 248, 314, 60, 26, dpi);
    unsafe {
        let font = GetStockObject(DEFAULT_GUI_FONT);
        for control in [hint, list, btn_add, btn_cancel] {
            SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
    if state.apps.is_empty() {
        // Keep the dialog usable even when no apps are available.
        let empty = wide("(표시할 앱이 없습니다)");
        unsafe {
            SendMessageW(
                list,
                LB_ADDSTRING,
                None,
                Some(LPARAM(empty.as_ptr() as isize)),
            );
        }
    }
    theme::apply_window_theme(parent, theme::is_dark());
}

fn accept_picker(state: &mut PickerState) {
    if state.apps.is_empty() {
        state.done = true;
        unsafe {
            let _ = DestroyWindow(state.hwnd);
        }
        return;
    }
    let index = unsafe { SendMessageW(state.list, LB_GETCURSEL, None, None).0 };
    if index < 0 {
        return;
    }
    let len = unsafe {
        SendMessageW(
            state.list,
            LB_GETTEXTLEN,
            Some(WPARAM(index as usize)),
            None,
        )
        .0
    };
    if len <= 0 {
        return;
    }
    let mut buf = vec![0u16; len as usize + 1];
    let copied = unsafe {
        SendMessageW(
            state.list,
            LB_GETTEXT,
            Some(WPARAM(index as usize)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0
    };
    if copied > 0 {
        state.result = Some(String::from_utf16_lossy(&buf[..copied as usize]));
    }
    state.done = true;
    unsafe {
        let _ = DestroyWindow(state.hwnd);
    }
}

fn cancel_picker(state: &mut PickerState) {
    state.done = true;
    unsafe {
        let _ = DestroyWindow(state.hwnd);
    }
}

/// Show the modal app picker owned by `owner`; returns the chosen process name.
pub fn pick_running_app(owner: HWND) -> Option<String> {
    let apps = collect_running_apps();
    let mut state = PickerState {
        hwnd: HWND::default(),
        list: HWND::default(),
        apps,
        result: None,
        done: false,
        brush: unsafe { CreateSolidBrush(theme::bg()) },
    };
    if state.brush.0.is_null() {
        return None;
    }
    let hinst = current_hinstance();
    let dpi = if owner.0.is_null() {
        96
    } else {
        get_dpi(owner)
    };
    let width = scale_logical(LOGICAL_W, dpi);
    let height = scale_logical(LOGICAL_H, dpi);
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("DalbearAppPicker"),
            w!("실행 중인 앱 선택"),
            window_style(),
            0,
            0,
            width,
            height,
            Some(owner),
            None,
            Some(hinst),
            Some(&state as *const PickerState as *const c_void),
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(_) => {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(state.brush.0));
            }
            return None;
        }
    };
    unsafe {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let _ = AdjustWindowRectExForDpi(&mut rc, window_style(), false, WINDOW_EX_STYLE(0), dpi);
        let win_w = rc.right - rc.left;
        let win_h = rc.bottom - rc.top;
        let mut orc = RECT::default();
        if owner.0.is_null() || GetWindowRect(owner, &mut orc).is_err() {
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            orc = RECT {
                left: 0,
                top: 0,
                right: sw,
                bottom: sh,
            };
        }
        let x = ((orc.left + orc.right) / 2 - win_w / 2).max(0);
        let y = ((orc.top + orc.bottom) / 2 - win_h / 2).max(0);
        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            win_w,
            win_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        if !owner.0.is_null() {
            let _ = EnableWindow(owner, false);
        }
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(state.list));
        let mut msg = MSG::default();
        while !state.done {
            let ret = GetMessageW(&mut msg, None, 0, 0);
            if ret.0 == 0 {
                PostQuitMessage(msg.wParam.0 as i32);
                state.done = true;
                break;
            }
            if ret.0 == -1 {
                state.done = true;
                break;
            }
            if msg.message == WM_KEYDOWN && msg.wParam.0 as u32 == VK_ESCAPE.0 as u32 {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                continue;
            }
            if IsDialogMessageW(hwnd, &msg).as_bool() {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
        if !owner.0.is_null() {
            let _ = EnableWindow(owner, true);
            let _ = SetForegroundWindow(owner);
        }
        let _ = DeleteObject(HGDIOBJ(state.brush.0));
    }
    state.result
}

pub(super) unsafe extern "system" fn picker_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let ptr = (*cs).lpCreateParams as *mut PickerState;
                if !ptr.is_null() {
                    (*ptr).hwnd = hwnd;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PickerState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *ptr;
        match msg {
            WM_CREATE => {
                create_controls(state);
                LRESULT(0)
            }
            WM_CLOSE => {
                cancel_picker(state);
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = wparam.0 & 0xFFFF;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if (id == ID_LIST && code == LBN_DBLCLK) || (id == ID_ADD && code == BN_CLICKED) {
                    accept_picker(state);
                } else if id == ID_CANCEL || id == 2 {
                    cancel_picker(state);
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, theme::bg());
                SetTextColor(hdc, theme::text());
                LRESULT(state.brush.0 as isize)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
