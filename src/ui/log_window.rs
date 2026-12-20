//! In-app read-only log viewer window.

use super::*;
use crate::log;
use crate::theme;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, HBRUSH, HDC, HGDIOBJ, SetBkColor, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::SystemServices::SS_LEFT;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, GetClientRect, GetSystemMetrics,
    GetWindowLongPtrW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_NCCREATE, WS_BORDER, WS_CAPTION, WS_CHILD, WS_HSCROLL, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};

const LOGICAL_W: i32 = 480;
const LOGICAL_H: i32 = 420;
const LOG_TAIL_BYTES: usize = 256 * 1024;
const EM_SCROLLCARET: u32 = 0x00B7;

const ID_EDIT_LOG: usize = 871;
const ID_BTN_REFRESH: usize = 872;
const ID_BTN_CLOSE: usize = 873;

fn window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0)
}

pub struct LogWindow {
    main_hwnd: HWND,
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bg_brush: HBRUSH,
    edt_log: HWND,
    lbl_path: HWND,
    btn_refresh: HWND,
    btn_close: HWND,
}

impl Default for LogWindow {
    fn default() -> Self {
        Self {
            main_hwnd: HWND::default(),
            hwnd: HWND::default(),
            dpi: 96,
            fonts: Fonts::default(),
            bg_brush: HBRUSH::default(),
            edt_log: HWND::default(),
            lbl_path: HWND::default(),
            btn_refresh: HWND::default(),
            btn_close: HWND::default(),
        }
    }
}

impl Drop for LogWindow {
    fn drop(&mut self) {
        self.fonts.delete();
        if !self.bg_brush.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

impl LogWindow {
    pub fn init(&mut self, main_hwnd: HWND) {
        self.main_hwnd = main_hwnd;
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn open(&mut self) {
        if self.hwnd.0.is_null() {
            let hinst = current_hinstance();
            let ptr = self as *const Self as *const c_void;
            let created = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("DalbearLogViewer"),
                    w!("DalbearCleaner 로그"),
                    window_style(),
                    0,
                    0,
                    LOGICAL_W,
                    LOGICAL_H,
                    Some(self.main_hwnd),
                    None,
                    Some(hinst),
                    Some(ptr),
                )
            };
            if let Err(err) = created {
                log::error(&format!("로그 창 생성 실패: {err}"));
                return;
            }
        }
        self.refresh_log();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.edt_log));
        }
    }

    pub fn hide_window(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    pub fn destroy(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }

    pub fn set_theme(&mut self, dark: bool) {
        if self.hwnd.0.is_null() {
            return;
        }
        theme::replace_brush(&mut self.bg_brush);
        theme::apply_window_theme(self.hwnd, dark);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    fn on_create(&mut self) {
        self.dpi = get_dpi(self.hwnd);
        if self.fonts.title.0.is_null() {
            self.fonts = Fonts::create(self.dpi);
        } else {
            let old = std::mem::replace(&mut self.fonts, Fonts::create(self.dpi));
            old.delete();
        }
        if self.bg_brush.0.is_null() {
            self.bg_brush = unsafe { CreateSolidBrush(theme::bg()) };
        }
        let hinst = current_hinstance();
        let parent = self.hwnd;
        self.btn_refresh = make_button(parent, "새로고침", ID_BTN_REFRESH, hinst, false);
        self.lbl_path = make_label(parent, "", SS_LEFT, hinst);
        self.btn_close = make_button(parent, "닫기", ID_BTN_CLOSE, hinst, false);
        let style = WS_CHILD
            | WS_VISIBLE
            | WS_BORDER
            | WS_TABSTOP
            | WS_VSCROLL
            | WS_HSCROLL
            | WINDOW_STYLE(
                ES_MULTILINE as u32
                    | ES_READONLY as u32
                    | ES_AUTOVSCROLL as u32
                    | ES_AUTOHSCROLL as u32,
            );
        self.edt_log = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR::null(),
                style,
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(ID_EDIT_LOG as *mut c_void)),
                Some(hinst),
                None,
            )
        }
        .unwrap_or_default();
        self.apply_fonts();
        self.layout();
        self.resize_and_center();
        theme::apply_window_theme(self.hwnd, theme::is_dark());
    }

    fn apply_fonts(&self) {
        unsafe {
            set_font(self.btn_refresh, self.fonts.body);
            set_font(self.btn_close, self.fonts.body);
            set_font(self.lbl_path, self.fonts.small);
            set_font(self.edt_log, self.fonts.small);
        }
    }

    fn layout(&self) {
        place_rect(self.btn_refresh, 12, 12, 80, 24, self.dpi);
        place_rect(self.lbl_path, 100, 17, 280, 14, self.dpi);
        place_rect(self.btn_close, 388, 12, 80, 24, self.dpi);
        place_rect(self.edt_log, 12, 44, 456, 360, self.dpi);
    }

    fn resize_and_center(&self) {
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: scale_logical(LOGICAL_W, self.dpi),
            bottom: scale_logical(LOGICAL_H, self.dpi),
        };
        unsafe {
            let _ = AdjustWindowRectExForDpi(
                &mut rc,
                window_style(),
                false,
                WINDOW_EX_STYLE(0),
                self.dpi,
            );
            let width = rc.right - rc.left;
            let height = rc.bottom - rc.top;
            let screen_w = GetSystemMetrics(SM_CXSCREEN);
            let screen_h = GetSystemMetrics(SM_CYSCREEN);
            let x = ((screen_w - width) / 2).max(0);
            let y = ((screen_h - height) / 2).max(0);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                x,
                y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn on_dpi(&mut self, dpi: u32) {
        let dpi = if dpi < 48 { 96 } else { dpi };
        if self.dpi == dpi {
            return;
        }
        let old = std::mem::replace(&mut self.fonts, Fonts::create(dpi));
        self.dpi = dpi;
        self.apply_fonts();
        old.delete();
        self.layout();
    }

    fn on_destroy(&mut self) {
        self.hwnd = HWND::default();
    }

    fn refresh_log(&mut self) {
        if self.edt_log.0.is_null() {
            return;
        }
        let path = log::log_path();
        let tail = log::read_tail(&path, LOG_TAIL_BYTES);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        set_text(
            self.lbl_path,
            &format!("{} ({})", path.display(), crate::util::format_freed(size)),
        );
        let text = if tail.trim().is_empty() {
            "(로그 내용이 없습니다)".to_string()
        } else {
            tail
        };
        set_text(self.edt_log, &text);
        let end = text.encode_utf16().count();
        unsafe {
            SendMessageW(
                self.edt_log,
                EM_SETSEL,
                Some(WPARAM(end)),
                Some(LPARAM(end as isize)),
            );
            SendMessageW(self.edt_log, EM_SCROLLCARET, None, None);
        }
    }

    fn on_command(&mut self, wparam: WPARAM) {
        let id = wparam.0 & 0xFFFF;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        match id {
            ID_BTN_REFRESH if code == BN_CLICKED => self.refresh_log(),
            ID_BTN_CLOSE if code == BN_CLICKED => self.hide_window(),
            _ => {}
        }
    }
}

pub(super) unsafe extern "system" fn log_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let ptr = (*cs).lpCreateParams as *mut LogWindow;
                if !ptr.is_null() {
                    let lw = &mut *ptr;
                    lw.hwnd = hwnd;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LogWindow;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let lw = &mut *ptr;
        match msg {
            WM_CREATE => {
                lw.on_create();
                LRESULT(0)
            }
            WM_CLOSE => {
                lw.hide_window();
                LRESULT(0)
            }
            WM_DESTROY => {
                lw.on_destroy();
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                let rect = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                lw.on_dpi(dpi);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, lw.bg_brush);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, theme::bg());
                SetTextColor(hdc, theme::text());
                LRESULT(lw.bg_brush.0 as isize)
            }
            WM_COMMAND => {
                lw.on_command(wparam);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
