//! Separate window for editing the global hotkeys (manual clean, clipboard
//! open/pause and night color pause) with direct key-chord capture.

use super::*;
use crate::app::Shared;
use crate::config::{
    self, Config, DEFAULT_CLEAN_HOTKEY, DEFAULT_CLIPBOARD_HOTKEY, DEFAULT_CLIPBOARD_PAUSE_HOTKEY,
    DEFAULT_NIGHT_PAUSE_HOTKEY, HotkeyChord,
};
use crate::log;
use crate::theme;
use crate::util::wide;
use std::sync::Arc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, HBRUSH, HDC, HGDIOBJ, SetBkColor, SetBkMode,
    SetTextColor, TRANSPARENT,
};
use windows::Win32::System::SystemServices::SS_LEFT;
use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, IsWindowVisible, MB_ICONERROR, MB_OK,
    MSG, MessageBoxW, PostMessageW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, WA_INACTIVE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_NCCREATE, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_CAPTION,
    WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::PCWSTR;

const LOGICAL_W: i32 = 400;
const LOGICAL_H: i32 = 434;

const ID_BTN_CLEAN: usize = 821;
const ID_BTN_CLEAN_RESET: usize = 822;
const ID_BTN_CLIP: usize = 823;
const ID_BTN_CLIP_RESET: usize = 824;
const ID_BTN_CLOSE: usize = 825;
const ID_BTN_CLIP_PAUSE: usize = 826;
const ID_BTN_CLIP_PAUSE_RESET: usize = 827;
const ID_BTN_NIGHT_PAUSE: usize = 828;
const ID_BTN_NIGHT_PAUSE_RESET: usize = 829;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HotkeySlot {
    Clean,
    Clipboard,
    ClipboardPause,
    NightPause,
}

fn window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0)
}

pub struct HotkeyWindow {
    shared: Option<Arc<Shared>>,
    main_hwnd: HWND,
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bg_brush: HBRUSH,
    lbl_heading: HWND,
    lbl_clean_title: HWND,
    btn_clean: HWND,
    btn_clean_reset: HWND,
    lbl_clean_hint: HWND,
    lbl_clip_title: HWND,
    btn_clip: HWND,
    btn_clip_reset: HWND,
    lbl_clip_hint: HWND,
    lbl_clip_pause_title: HWND,
    btn_clip_pause: HWND,
    btn_clip_pause_reset: HWND,
    lbl_clip_pause_hint: HWND,
    lbl_night_pause_title: HWND,
    btn_night_pause: HWND,
    btn_night_pause_reset: HWND,
    lbl_night_pause_hint: HWND,
    lbl_hint: HWND,
    btn_close: HWND,
    capturing: Option<HotkeySlot>,
}

impl Default for HotkeyWindow {
    fn default() -> Self {
        Self {
            shared: None,
            main_hwnd: HWND::default(),
            hwnd: HWND::default(),
            dpi: 96,
            fonts: Fonts::default(),
            bg_brush: HBRUSH::default(),
            lbl_heading: HWND::default(),
            lbl_clean_title: HWND::default(),
            btn_clean: HWND::default(),
            btn_clean_reset: HWND::default(),
            lbl_clean_hint: HWND::default(),
            lbl_clip_title: HWND::default(),
            btn_clip: HWND::default(),
            btn_clip_reset: HWND::default(),
            lbl_clip_hint: HWND::default(),
            lbl_clip_pause_title: HWND::default(),
            btn_clip_pause: HWND::default(),
            btn_clip_pause_reset: HWND::default(),
            lbl_clip_pause_hint: HWND::default(),
            lbl_night_pause_title: HWND::default(),
            btn_night_pause: HWND::default(),
            btn_night_pause_reset: HWND::default(),
            lbl_night_pause_hint: HWND::default(),
            lbl_hint: HWND::default(),
            btn_close: HWND::default(),
            capturing: None,
        }
    }
}

impl Drop for HotkeyWindow {
    fn drop(&mut self) {
        self.fonts.delete();
        if !self.bg_brush.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

impl HotkeyWindow {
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
        self.capturing = None;
        if self.hwnd.0.is_null() {
            let hinst = current_hinstance();
            let ptr = self as *const Self as *const c_void;
            let created = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("DalbearHotkeys"),
                    w!("DalbearCleaner 전역 단축키"),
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
                log::error(&format!("전역 단축키 창 생성 실패: {err}"));
                return;
            }
        }
        self.refresh_labels();
        self.restore_hints();
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = SetFocus(Some(self.btn_clean));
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

    /// Refresh button labels after settings are restored from the main window.
    pub fn refresh_from_config(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        self.capturing = None;
        self.refresh_labels();
        self.restore_hints();
    }

    fn shared_clone(&self) -> Option<Arc<Shared>> {
        self.shared.clone()
    }

    fn config_snapshot(&self) -> Option<Config> {
        let shared = self.shared.as_ref()?;
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        Some(cfg)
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
        self.lbl_heading = make_label(parent, "전역 단축키", SS_LEFT, hinst);
        self.lbl_clean_title = make_label(parent, "메모리 즉시 정리", SS_LEFT, hinst);
        self.btn_clean = make_button(parent, "Ctrl+Alt+M", ID_BTN_CLEAN, hinst, false);
        self.btn_clean_reset = make_button(parent, "초기화", ID_BTN_CLEAN_RESET, hinst, false);
        self.lbl_clean_hint = make_label(
            parent,
            "설정의 전역 단축키를 켜면 다른 앱 사용 중에도 동작합니다.",
            SS_LEFT,
            hinst,
        );
        self.lbl_clip_title = make_label(parent, "클립보드 기록 열기", SS_LEFT, hinst);
        self.btn_clip = make_button(parent, "Ctrl+Alt+V", ID_BTN_CLIP, hinst, false);
        self.btn_clip_reset = make_button(parent, "초기화", ID_BTN_CLIP_RESET, hinst, false);
        self.lbl_clip_hint = make_label(
            parent,
            "도구 탭의 단축키로 열기를 켜면 다른 앱 사용 중에도 동작합니다.",
            SS_LEFT,
            hinst,
        );
        self.lbl_clip_pause_title = make_label(parent, "클립보드 기록 일시 정지", SS_LEFT, hinst);
        self.btn_clip_pause = make_button(parent, "Ctrl+Alt+P", ID_BTN_CLIP_PAUSE, hinst, false);
        self.btn_clip_pause_reset =
            make_button(parent, "초기화", ID_BTN_CLIP_PAUSE_RESET, hinst, false);
        self.lbl_clip_pause_hint = make_label(
            parent,
            "클립보드 보호 창의 일시정지 단축키를 켜면 기록을 잠시 멈춥니다.",
            SS_LEFT,
            hinst,
        );
        self.lbl_night_pause_title = make_label(parent, "야간 색온도 일시 중지", SS_LEFT, hinst);
        self.btn_night_pause = make_button(parent, "Ctrl+Alt+N", ID_BTN_NIGHT_PAUSE, hinst, false);
        self.btn_night_pause_reset =
            make_button(parent, "초기화", ID_BTN_NIGHT_PAUSE_RESET, hinst, false);
        self.lbl_night_pause_hint = make_label(
            parent,
            "야간 탭의 단축키로 일시정지를 켜면 야간 색온도를 바로 끄고 켭니다.",
            SS_LEFT,
            hinst,
        );
        self.lbl_hint = make_label(
            parent,
            "변경할 단축키 버튼을 누른 뒤 새 키 조합을 누르세요. Esc로 취소합니다.\nCtrl/Alt/Win 중 하나 이상과 영문·숫자·F1~F12 키를 사용할 수 있습니다.",
            SS_LEFT,
            hinst,
        );
        self.btn_close = make_button(parent, "닫기", ID_BTN_CLOSE, hinst, false);
        self.apply_fonts();
        self.layout();
        self.resize_and_center();
        theme::apply_window_theme(self.hwnd, theme::is_dark());
    }

    fn apply_fonts(&self) {
        unsafe {
            set_font(self.lbl_heading, self.fonts.title);
            for title in [
                self.lbl_clean_title,
                self.lbl_clip_title,
                self.lbl_clip_pause_title,
                self.lbl_night_pause_title,
            ] {
                set_font(title, self.fonts.group);
            }
            for button in [
                self.btn_clean,
                self.btn_clean_reset,
                self.btn_clip,
                self.btn_clip_reset,
                self.btn_clip_pause,
                self.btn_clip_pause_reset,
                self.btn_night_pause,
                self.btn_night_pause_reset,
                self.btn_close,
            ] {
                set_font(button, self.fonts.body);
            }
            for label in [
                self.lbl_clean_hint,
                self.lbl_clip_hint,
                self.lbl_clip_pause_hint,
                self.lbl_night_pause_hint,
                self.lbl_hint,
            ] {
                set_font(label, self.fonts.small);
            }
        }
    }

    fn layout(&self) {
        place_rect(self.lbl_heading, 16, 14, 368, 20, self.dpi);
        place_rect(self.lbl_clean_title, 24, 44, 352, 18, self.dpi);
        place_rect(self.btn_clean, 24, 66, 210, 28, self.dpi);
        place_rect(self.btn_clean_reset, 240, 66, 76, 28, self.dpi);
        place_rect(self.lbl_clean_hint, 24, 98, 352, 16, self.dpi);
        place_rect(self.lbl_clip_title, 24, 122, 352, 18, self.dpi);
        place_rect(self.btn_clip, 24, 144, 210, 28, self.dpi);
        place_rect(self.btn_clip_reset, 240, 144, 76, 28, self.dpi);
        place_rect(self.lbl_clip_hint, 24, 176, 352, 16, self.dpi);
        place_rect(self.lbl_clip_pause_title, 24, 200, 352, 18, self.dpi);
        place_rect(self.btn_clip_pause, 24, 222, 210, 28, self.dpi);
        place_rect(self.btn_clip_pause_reset, 240, 222, 76, 28, self.dpi);
        place_rect(self.lbl_clip_pause_hint, 24, 254, 352, 16, self.dpi);
        place_rect(self.lbl_night_pause_title, 24, 278, 352, 18, self.dpi);
        place_rect(self.btn_night_pause, 24, 300, 210, 28, self.dpi);
        place_rect(self.btn_night_pause_reset, 240, 300, 76, 28, self.dpi);
        place_rect(self.lbl_night_pause_hint, 24, 332, 352, 16, self.dpi);
        place_rect(self.lbl_hint, 24, 356, 352, 30, self.dpi);
        place_rect(self.btn_close, 304, 394, 72, 26, self.dpi);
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
        self.capturing = None;
    }

    fn refresh_labels(&self) {
        let Some(cfg) = self.config_snapshot() else {
            return;
        };
        set_text(self.btn_clean, &cfg.hotkeys.clean.label());
        set_text(self.btn_clip, &cfg.hotkeys.clipboard.label());
        set_text(self.btn_clip_pause, &cfg.hotkeys.clipboard_pause.label());
        set_text(self.btn_night_pause, &cfg.hotkeys.night_pause.label());
    }

    fn restore_hints(&self) {
        set_text(
            self.lbl_clean_hint,
            "설정의 전역 단축키를 켜면 다른 앱 사용 중에도 동작합니다.",
        );
        set_text(
            self.lbl_clip_hint,
            "도구 탭의 단축키로 열기를 켜면 다른 앱 사용 중에도 동작합니다.",
        );
        set_text(
            self.lbl_clip_pause_hint,
            "클립보드 보호 창의 일시정지 단축키를 켜면 기록을 잠시 멈춥니다.",
        );
        set_text(
            self.lbl_night_pause_hint,
            "야간 탭의 단축키로 일시정지를 켜면 야간 색온도를 바로 끄고 켭니다.",
        );
    }

    fn cancel_capture(&mut self) {
        if self.capturing.take().is_some() {
            self.refresh_labels();
            self.restore_hints();
        }
    }

    fn slot_button(&self, slot: HotkeySlot) -> HWND {
        match slot {
            HotkeySlot::Clean => self.btn_clean,
            HotkeySlot::Clipboard => self.btn_clip,
            HotkeySlot::ClipboardPause => self.btn_clip_pause,
            HotkeySlot::NightPause => self.btn_night_pause,
        }
    }

    fn slot_hint(&self, slot: HotkeySlot) -> HWND {
        match slot {
            HotkeySlot::Clean => self.lbl_clean_hint,
            HotkeySlot::Clipboard => self.lbl_clip_hint,
            HotkeySlot::ClipboardPause => self.lbl_clip_pause_hint,
            HotkeySlot::NightPause => self.lbl_night_pause_hint,
        }
    }

    fn begin_capture(&mut self, slot: HotkeySlot) {
        self.refresh_labels();
        self.restore_hints();
        self.capturing = Some(slot);
        set_text(self.slot_button(slot), "새 단축키를 누르세요...");
        set_text(
            self.slot_hint(slot),
            "Esc: 취소 · Ctrl/Alt/Win 중 하나 이상 + 영문·숫자·F1~F12",
        );
    }

    fn set_slot_hint(&self, slot: HotkeySlot, text: &str) {
        set_text(self.slot_hint(slot), text);
    }

    /// Handle Esc (close) and key capture before dialog navigation runs.
    pub fn pre_translate_key(&mut self, msg: &MSG) -> bool {
        if self.hwnd.0.is_null() || !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return false;
        }
        if unsafe { GetForegroundWindow() } != self.hwnd {
            return false;
        }
        if let Some(slot) = self.capturing {
            if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
                self.handle_capture_key(slot, msg.wParam.0 as u32);
                return true;
            }
            return matches!(msg.message, WM_KEYUP | WM_SYSKEYUP);
        }
        if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE.0 as usize {
            self.hide_window();
            return true;
        }
        false
    }

    fn handle_capture_key(&mut self, slot: HotkeySlot, vk: u32) {
        if vk == VK_ESCAPE.0 as u32 {
            self.cancel_capture();
            return;
        }
        if is_modifier_key(vk) {
            return;
        }
        let (ctrl, alt, shift, win) = modifier_state();
        let chord = HotkeyChord {
            ctrl,
            alt,
            shift,
            win,
            key: vk,
        };
        if !chord.is_valid() {
            let message = if !chord.has_primary_modifier() {
                "Ctrl, Alt, Win 중 하나 이상을 포함해야 합니다."
            } else {
                "지원하지 않는 키입니다. 영문·숫자·F1~F12 키를 사용하세요."
            };
            self.set_slot_hint(slot, message);
            return;
        }
        match self.apply_chord_change(slot, chord) {
            Ok(()) => {
                self.capturing = None;
                self.refresh_labels();
                self.restore_hints();
                let button = self.slot_button(slot);
                unsafe {
                    let _ = SetFocus(Some(button));
                }
            }
            Err(err) => {
                self.capturing = None;
                self.refresh_labels();
                self.restore_hints();
                self.show_error("단축키 변경 실패", &err);
                let button = self.slot_button(slot);
                unsafe {
                    let _ = SetFocus(Some(button));
                }
            }
        }
    }

    fn reset_slot(&mut self, slot: HotkeySlot) {
        let chord = match slot {
            HotkeySlot::Clean => DEFAULT_CLEAN_HOTKEY,
            HotkeySlot::Clipboard => DEFAULT_CLIPBOARD_HOTKEY,
            HotkeySlot::ClipboardPause => DEFAULT_CLIPBOARD_PAUSE_HOTKEY,
            HotkeySlot::NightPause => DEFAULT_NIGHT_PAUSE_HOTKEY,
        };
        self.capturing = None;
        match self.apply_chord_change(slot, chord) {
            Ok(()) => {
                self.refresh_labels();
                self.restore_hints();
            }
            Err(err) => {
                self.refresh_labels();
                self.restore_hints();
                self.show_error("단축키 초기화 실패", &err);
            }
        }
    }

    fn apply_chord_change(&self, slot: HotkeySlot, chord: HotkeyChord) -> Result<(), String> {
        let Some(shared) = self.shared_clone() else {
            return Err("애플리케이션 상태를 사용할 수 없습니다.".to_string());
        };
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let (others, old_chord, enabled, id) = match slot {
            HotkeySlot::Clean => (
                [
                    cfg.hotkeys.clipboard,
                    cfg.hotkeys.clipboard_pause,
                    cfg.hotkeys.night_pause,
                ],
                cfg.hotkeys.clean,
                cfg.general.hotkey_enabled,
                crate::hotkey::HOTKEY_ID,
            ),
            HotkeySlot::Clipboard => (
                [
                    cfg.hotkeys.clean,
                    cfg.hotkeys.clipboard_pause,
                    cfg.hotkeys.night_pause,
                ],
                cfg.hotkeys.clipboard,
                cfg.clipboard.open_hotkey_enabled,
                crate::hotkey::HOTKEY_CLIPBOARD_ID,
            ),
            HotkeySlot::ClipboardPause => (
                [
                    cfg.hotkeys.clean,
                    cfg.hotkeys.clipboard,
                    cfg.hotkeys.night_pause,
                ],
                cfg.hotkeys.clipboard_pause,
                cfg.clipboard.pause_hotkey_enabled,
                crate::hotkey::HOTKEY_CLIPBOARD_PAUSE_ID,
            ),
            HotkeySlot::NightPause => (
                [
                    cfg.hotkeys.clean,
                    cfg.hotkeys.clipboard,
                    cfg.hotkeys.clipboard_pause,
                ],
                cfg.hotkeys.night_pause,
                cfg.night_color.pause_hotkey_enabled,
                crate::hotkey::HOTKEY_NIGHT_PAUSE_ID,
            ),
        };
        if chord == old_chord {
            return Ok(());
        }
        if others.contains(&chord) {
            return Err("다른 전역 단축키와 같은 조합입니다.".to_string());
        }
        if !chord.is_valid() {
            return Err("유효하지 않은 단축키 조합입니다.".to_string());
        }
        let main_hwnd = self.main_hwnd;
        if enabled {
            let _ = crate::hotkey::unregister_id(main_hwnd, id);
            if let Err(err) = crate::hotkey::register_chord(main_hwnd, id, &chord) {
                let _ = crate::hotkey::register_chord(main_hwnd, id, &old_chord);
                return Err(format!(
                    "새 단축키를 등록하지 못했습니다. 다른 앱이 사용 중일 수 있습니다.\n{err}"
                ));
            }
        }
        let mut candidate = cfg;
        match slot {
            HotkeySlot::Clean => candidate.hotkeys.clean = chord,
            HotkeySlot::Clipboard => candidate.hotkeys.clipboard = chord,
            HotkeySlot::ClipboardPause => candidate.hotkeys.clipboard_pause = chord,
            HotkeySlot::NightPause => candidate.hotkeys.night_pause = chord,
        }
        if let Err(err) = config::save(&candidate) {
            if enabled {
                let _ = crate::hotkey::unregister_id(main_hwnd, id);
                let _ = crate::hotkey::register_chord(main_hwnd, id, &old_chord);
            }
            return Err(format!("설정을 저장하지 못했습니다.\n{err}"));
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
        if let Some(main) = shared.hwnd() {
            unsafe {
                let _ = PostMessageW(
                    Some(main),
                    crate::app::WM_APP_HOTKEY_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        log::info(&format!("전역 단축키 변경: {}", chord.label()));
        Ok(())
    }

    fn on_command(&mut self, wparam: WPARAM) {
        let id = wparam.0 & 0xFFFF;
        match id {
            ID_BTN_CLEAN => self.begin_capture(HotkeySlot::Clean),
            ID_BTN_CLEAN_RESET => self.reset_slot(HotkeySlot::Clean),
            ID_BTN_CLIP => self.begin_capture(HotkeySlot::Clipboard),
            ID_BTN_CLIP_RESET => self.reset_slot(HotkeySlot::Clipboard),
            ID_BTN_CLIP_PAUSE => self.begin_capture(HotkeySlot::ClipboardPause),
            ID_BTN_CLIP_PAUSE_RESET => self.reset_slot(HotkeySlot::ClipboardPause),
            ID_BTN_NIGHT_PAUSE => self.begin_capture(HotkeySlot::NightPause),
            ID_BTN_NIGHT_PAUSE_RESET => self.reset_slot(HotkeySlot::NightPause),
            ID_BTN_CLOSE => self.hide_window(),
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

fn is_modifier_key(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

fn key_down(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}

fn modifier_state() -> (bool, bool, bool, bool) {
    let ctrl = key_down(VK_CONTROL.0 as i32) || key_down(0xA2) || key_down(0xA3);
    let alt = key_down(VK_MENU.0 as i32) || key_down(0xA4) || key_down(0xA5);
    let shift = key_down(VK_SHIFT.0 as i32) || key_down(0xA0) || key_down(0xA1);
    let win = key_down(VK_LWIN.0 as i32) || key_down(VK_RWIN.0 as i32);
    (ctrl, alt, shift, win)
}

pub(super) unsafe extern "system" fn hotkey_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let ptr = (*cs).lpCreateParams as *mut HotkeyWindow;
                if !ptr.is_null() {
                    let hw = &mut *ptr;
                    hw.hwnd = hwnd;
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HotkeyWindow;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let hw = &mut *ptr;
        match msg {
            WM_CREATE => {
                hw.on_create();
                LRESULT(0)
            }
            WM_CLOSE => {
                hw.hide_window();
                LRESULT(0)
            }
            WM_DESTROY => {
                hw.on_destroy();
                LRESULT(0)
            }
            WM_ACTIVATE => {
                if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                    hw.cancel_capture();
                }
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
                hw.on_dpi(dpi);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, hw.bg_brush);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, theme::bg());
                SetTextColor(hdc, theme::text());
                LRESULT(hw.bg_brush.0 as isize)
            }
            WM_COMMAND => {
                hw.on_command(wparam);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_keys_and_esc_are_not_primary_keys() {
        for vk in [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA2, 0xA4] {
            assert!(is_modifier_key(vk));
        }
        assert!(!is_modifier_key(b'K' as u32));
        assert!(!is_modifier_key(0x70));
    }
}
