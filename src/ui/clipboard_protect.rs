//! Settings window for clipboard protection: excluded applications,
//! financial-number masking and the clipboard pause hotkey toggle.

use super::*;
use crate::app::Shared;
use crate::config::{self, Config};
use crate::log;
use crate::util::wide;
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, HBRUSH, HDC, HGDIOBJ, SetBkColor, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::SystemServices::SS_LEFT;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, EN_KILLFOCUS,
    GWLP_USERDATA, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, MB_ICONERROR, MB_OK,
    MessageBoxW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_NCCREATE, WS_CAPTION,
    WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::PCWSTR;

const LOGICAL_W: i32 = 400;
const LOGICAL_H: i32 = 378;

const ID_EDIT_EXCLUDED: usize = 841;
const ID_CHK_MASK: usize = 842;
const ID_CHK_PAUSE_HOTKEY: usize = 843;
const ID_BTN_SAVE: usize = 844;
const ID_BTN_CLOSE: usize = 845;

fn window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0)
}

fn pause_hotkey_text(chord_label: &str) -> String {
    format!("전역 단축키로 클립보드 기록 일시 정지 ({chord_label})")
}

pub struct ClipboardProtectWindow {
    shared: Option<Arc<Shared>>,
    main_hwnd: HWND,
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bg_brush: HBRUSH,
    lbl_heading: HWND,
    lbl_excluded: HWND,
    edt_excluded: HWND,
    chk_mask: HWND,
    chk_pause_hotkey: HWND,
    lbl_note: HWND,
    btn_save: HWND,
    btn_close: HWND,
}

impl Default for ClipboardProtectWindow {
    fn default() -> Self {
        Self {
            shared: None,
            main_hwnd: HWND::default(),
            hwnd: HWND::default(),
            dpi: 96,
            fonts: Fonts::default(),
            bg_brush: HBRUSH::default(),
            lbl_heading: HWND::default(),
            lbl_excluded: HWND::default(),
            edt_excluded: HWND::default(),
            chk_mask: HWND::default(),
            chk_pause_hotkey: HWND::default(),
            lbl_note: HWND::default(),
            btn_save: HWND::default(),
            btn_close: HWND::default(),
        }
    }
}

impl Drop for ClipboardProtectWindow {
    fn drop(&mut self) {
        self.fonts.delete();
        if !self.bg_brush.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

impl ClipboardProtectWindow {
    pub fn init(&mut self, shared: Arc<Shared>, main_hwnd: HWND) {
        self.shared = Some(shared);
        self.main_hwnd = main_hwnd;
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn open(&mut self) {
        if self.shared.is_none() {
            return;
        }
        if self.hwnd.0.is_null() {
            let hinst = current_hinstance();
            let ptr = self as *const Self as *const c_void;
            let created = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("DalbearClipProtect"),
                    w!("DalbearCleaner 클립보드 보호"),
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
                log::error(&format!("클립보드 보호 창 생성 실패: {err}"));
                return;
            }
        }
        self.refresh_from_config();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.edt_excluded));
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

    pub fn refresh_from_config(&mut self) {
        let Some(cfg) = self.config_snapshot() else {
            return;
        };
        if self.hwnd.0.is_null() {
            return;
        }
        set_text(self.edt_excluded, &cfg.clipboard.excluded_apps.join("\r\n"));
        set_check(self.chk_mask, cfg.clipboard.mask_financial);
        set_check(self.chk_pause_hotkey, cfg.clipboard.pause_hotkey_enabled);
        set_text(
            self.chk_pause_hotkey,
            &pause_hotkey_text(&cfg.hotkeys.clipboard_pause.label()),
        );
    }

    pub fn refresh_hotkey_labels(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let Some(cfg) = self.config_snapshot() else {
            return;
        };
        set_text(
            self.chk_pause_hotkey,
            &pause_hotkey_text(&cfg.hotkeys.clipboard_pause.label()),
        );
    }

    fn config_snapshot(&self) -> Option<Config> {
        let shared = self.shared.as_ref()?;
        Some(
            shared
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        )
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
            self.bg_brush = unsafe { CreateSolidBrush(COLOR_BG) };
        }
        let hinst = current_hinstance();
        let parent = self.hwnd;
        self.lbl_heading = make_label(parent, "클립보드 보호", SS_LEFT, hinst);
        self.lbl_excluded = make_label(
            parent,
            "기록에서 제외할 앱 (한 줄에 하나, 예: iexplore.exe)",
            SS_LEFT,
            hinst,
        );
        self.edt_excluded = make_multiline_edit(parent, "", ID_EDIT_EXCLUDED, hinst);
        self.chk_mask = make_checkbox(
            parent,
            "계좌·전화번호, 인증번호는 가려서 저장",
            ID_CHK_MASK,
            hinst,
        );
        self.chk_pause_hotkey = make_checkbox(
            parent,
            &pause_hotkey_text("Ctrl+Alt+P"),
            ID_CHK_PAUSE_HOTKEY,
            hinst,
        );
        self.lbl_note = make_label(
            parent,
            "제외 앱에서 복사한 내용은 기록되지 않습니다. 확장자 생략 시 .exe, 대소문자 무시.\n가려서 저장: 계좌·전화번호는 끝 4자리, 인증번호는 끝 2자리만 남기고 *로 가립니다.\n카드·주민번호와 비밀번호 관리자 제외 포맷은 항상 기록하지 않습니다.",
            SS_LEFT,
            hinst,
        );
        self.btn_save = make_button(parent, "제외 앱 저장", ID_BTN_SAVE, hinst, false);
        self.btn_close = make_button(parent, "닫기", ID_BTN_CLOSE, hinst, false);
        self.apply_fonts();
        self.layout();
        self.resize_and_center();
    }

    fn apply_fonts(&self) {
        unsafe {
            set_font(self.lbl_heading, self.fonts.title);
            set_font(self.lbl_excluded, self.fonts.small);
            set_font(self.edt_excluded, self.fonts.body);
            set_font(self.chk_mask, self.fonts.body);
            set_font(self.chk_pause_hotkey, self.fonts.body);
            set_font(self.lbl_note, self.fonts.small);
            set_font(self.btn_save, self.fonts.body);
            set_font(self.btn_close, self.fonts.body);
        }
    }

    fn layout(&self) {
        place_rect(self.lbl_heading, 16, 14, 368, 20, self.dpi);
        place_rect(self.lbl_excluded, 16, 42, 368, 14, self.dpi);
        place_rect(self.edt_excluded, 12, 60, 376, 144, self.dpi);
        place_rect(self.chk_mask, 24, 212, 352, 18, self.dpi);
        place_rect(self.chk_pause_hotkey, 24, 236, 352, 18, self.dpi);
        place_rect(self.lbl_note, 24, 260, 352, 70, self.dpi);
        place_rect(self.btn_save, 190, 340, 120, 26, self.dpi);
        place_rect(self.btn_close, 318, 340, 58, 26, self.dpi);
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

    fn commit_excluded_apps(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let text = get_text(self.edt_excluded);
        let normalized = config::parse_excluded_apps_text(&text);
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if cfg.clipboard.excluded_apps == normalized {
            return;
        }
        let mut candidate = cfg;
        candidate.clipboard.excluded_apps = normalized.clone();
        if let Err(err) = config::save(&candidate) {
            self.show_error(
                "설정 저장 실패",
                &format!("제외 앱 목록을 저장하지 못했습니다.\n{err}"),
            );
            self.refresh_from_config();
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
        set_text(self.edt_excluded, &normalized.join("\r\n"));
        log::info(&format!("클립보드 제외 앱 {}개 저장", normalized.len()));
    }

    fn set_mask_financial(&mut self, want: bool) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if cfg.clipboard.mask_financial == want {
            return;
        }
        let mut candidate = cfg;
        candidate.clipboard.mask_financial = want;
        if let Err(err) = config::save(&candidate) {
            set_check(self.chk_mask, !want);
            self.show_error(
                "설정 저장 실패",
                &format!("설정을 저장하지 못했습니다.\n{err}"),
            );
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
    }

    fn set_pause_hotkey_enabled(&mut self, want: bool) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if cfg.clipboard.pause_hotkey_enabled == want {
            return;
        }
        let chord = cfg.hotkeys.clipboard_pause;
        if want {
            if let Err(err) = crate::hotkey::register_clipboard_pause(self.main_hwnd, &chord) {
                set_check(self.chk_pause_hotkey, false);
                self.show_error(
                    "일시정지 단축키 등록 실패",
                    &format!("다른 앱이 사용 중일 수 있습니다.\n{err}"),
                );
                return;
            }
        } else if let Err(err) = crate::hotkey::unregister_clipboard_pause(self.main_hwnd) {
            log::warn(&format!("클립보드 일시정지 단축키 해제 실패: {err}"));
        }
        let mut candidate = cfg;
        candidate.clipboard.pause_hotkey_enabled = want;
        if let Err(err) = config::save(&candidate) {
            if want {
                let _ = crate::hotkey::unregister_clipboard_pause(self.main_hwnd);
            } else {
                let _ = crate::hotkey::register_clipboard_pause(self.main_hwnd, &chord);
            }
            set_check(self.chk_pause_hotkey, !want);
            self.show_error(
                "설정 저장 실패",
                &format!("설정을 저장하지 못했습니다.\n{err}"),
            );
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
        log::info(if want {
            "클립보드 일시정지 단축키 사용"
        } else {
            "클립보드 일시정지 단축키 해제"
        });
    }

    fn on_command(&mut self, wparam: WPARAM) {
        let id = wparam.0 & 0xFFFF;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        match id {
            ID_EDIT_EXCLUDED if code == EN_KILLFOCUS => self.commit_excluded_apps(),
            ID_CHK_MASK if code == BN_CLICKED => {
                let want = is_checked(self.chk_mask);
                self.set_mask_financial(want);
            }
            ID_CHK_PAUSE_HOTKEY if code == BN_CLICKED => {
                let want = is_checked(self.chk_pause_hotkey);
                self.set_pause_hotkey_enabled(want);
            }
            ID_BTN_SAVE if code == BN_CLICKED => self.commit_excluded_apps(),
            ID_BTN_CLOSE if code == BN_CLICKED => {
                self.commit_excluded_apps();
                self.hide_window();
            }
            _ => {}
        }
    }

    fn show_error(&self, title: &str, text: &str) {
        let title_w = wide(title);
        let text_w = wide(text);
        unsafe {
            MessageBoxW(
                Some(self.hwnd),
                PCWSTR(text_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

pub(super) unsafe extern "system" fn protect_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let ptr = (*cs).lpCreateParams as *mut ClipboardProtectWindow;
                if !ptr.is_null() {
                    let pw = &mut *ptr;
                    pw.hwnd = hwnd;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ClipboardProtectWindow;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let pw = &mut *ptr;
        match msg {
            WM_CREATE => {
                pw.on_create();
                LRESULT(0)
            }
            WM_CLOSE => {
                pw.commit_excluded_apps();
                pw.hide_window();
                LRESULT(0)
            }
            WM_DESTROY => {
                pw.on_destroy();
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
                pw.on_dpi(dpi);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, pw.bg_brush);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, COLOR_BG);
                SetTextColor(hdc, COLOR_TEXT);
                LRESULT(pw.bg_brush.0 as isize)
            }
            WM_COMMAND => {
                pw.on_command(wparam);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
