//! Settings window for clipboard protection: excluded applications,
//! sensitive/financial number masking, custom masked words and the clipboard
//! pause hotkey toggle.

use super::*;
use crate::app::Shared;
use crate::config::{self, Config};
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
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CBN_SELCHANGE, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow,
    EN_KILLFOCUS, GWLP_USERDATA, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, MB_ICONERROR,
    MB_OK, MessageBoxW, PostMessageW, SM_CXSCREEN, SM_CYSCREEN, SW_HIDE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED,
    WM_ERASEBKGND, WM_NCCREATE, WS_CAPTION, WS_OVERLAPPED, WS_SYSMENU,
};
use windows::core::PCWSTR;

const LOGICAL_W: i32 = 400;
const LOGICAL_H: i32 = 490;

const ID_EDIT_EXCLUDED: usize = 841;
const ID_CHK_MASK: usize = 842;
const ID_CHK_PAUSE_HOTKEY: usize = 843;
const ID_BTN_SAVE: usize = 844;
const ID_BTN_CLOSE: usize = 845;
const ID_BTN_PICK: usize = 846;
const ID_CHK_SENSITIVE_MASK: usize = 847;
const ID_EDIT_WORDS: usize = 848;
const ID_CMB_IMAGE_MB: usize = 849;
const ID_CMB_IMAGE_COUNT: usize = 850;

fn window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0)
}

fn pause_hotkey_text(chord_label: &str) -> String {
    format!("전역 단축키로 클립보드 기록 일시 정지 ({chord_label})")
}

const NOTE_TEXT: &str = "제외 앱 전면 시 기록 안 함(.exe 자동, 대소문자 무시).\n가려서 저장: 카드 끝4·주민 앞6, 계좌·전화 끝4, 인증번호 끝2자리.\n항상 가릴 단어는 대소문자 무시하고 *로 저장. 비밀번호 관리자 제외 포맷은 항상 미기록.";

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
    btn_pick: HWND,
    lbl_pick_hint: HWND,
    chk_sensitive_mask: HWND,
    chk_mask: HWND,
    chk_pause_hotkey: HWND,
    lbl_words: HWND,
    edt_words: HWND,
    lbl_image_mb: HWND,
    cmb_image_mb: HWND,
    lbl_image_count: HWND,
    cmb_image_count: HWND,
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
            btn_pick: HWND::default(),
            lbl_pick_hint: HWND::default(),
            chk_sensitive_mask: HWND::default(),
            chk_mask: HWND::default(),
            chk_pause_hotkey: HWND::default(),
            lbl_words: HWND::default(),
            edt_words: HWND::default(),
            lbl_image_mb: HWND::default(),
            cmb_image_mb: HWND::default(),
            lbl_image_count: HWND::default(),
            cmb_image_count: HWND::default(),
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

    pub fn refresh_from_config(&mut self) {
        let Some(cfg) = self.config_snapshot() else {
            return;
        };
        if self.hwnd.0.is_null() {
            return;
        }
        set_text(self.edt_excluded, &cfg.clipboard.excluded_apps.join("\r\n"));
        set_text(self.edt_words, &cfg.clipboard.sensitive_words.join("\r\n"));
        set_combo_by_value(
            self.cmb_image_mb,
            &crate::config::CLIPBOARD_IMAGE_MB_OPTIONS,
            cfg.clipboard.image_max_mb,
        );
        set_combo_by_value(
            self.cmb_image_count,
            &crate::config::CLIPBOARD_IMAGE_COUNT_OPTIONS,
            cfg.clipboard.image_max_items,
        );
        set_check(self.chk_sensitive_mask, cfg.clipboard.mask_sensitive);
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
            self.bg_brush = unsafe { CreateSolidBrush(theme::bg()) };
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
        self.btn_pick = make_button(parent, "실행 중인 앱에서 추가", ID_BTN_PICK, hinst, false);
        self.lbl_pick_hint = make_label(parent, "입력란 이탈·저장 시 적용", SS_LEFT, hinst);
        self.chk_sensitive_mask = make_checkbox(
            parent,
            "카드·주민번호도 가려서 저장 (끄면 기록 안 함)",
            ID_CHK_SENSITIVE_MASK,
            hinst,
        );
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
        self.lbl_words = make_label(
            parent,
            "항상 가릴 단어 (줄바꿈 또는 쉼표로 구분, 최대 50개)",
            SS_LEFT,
            hinst,
        );
        self.edt_words = make_multiline_edit(parent, "", ID_EDIT_WORDS, hinst);
        let image_mb_items: Vec<String> = crate::config::CLIPBOARD_IMAGE_MB_OPTIONS
            .iter()
            .map(|v| format!("{v} MB"))
            .collect();
        let image_count_items: Vec<String> = crate::config::CLIPBOARD_IMAGE_COUNT_OPTIONS
            .iter()
            .map(|v| format!("{v}개"))
            .collect();
        self.lbl_image_mb = make_label(parent, "이미지 크기", SS_LEFT, hinst);
        self.cmb_image_mb = make_combo(parent, ID_CMB_IMAGE_MB, &image_mb_items, hinst);
        self.lbl_image_count = make_label(parent, "이미지 개수", SS_LEFT, hinst);
        self.cmb_image_count = make_combo(parent, ID_CMB_IMAGE_COUNT, &image_count_items, hinst);
        self.lbl_note = make_label(parent, NOTE_TEXT, SS_LEFT, hinst);
        self.btn_save = make_button(parent, "저장", ID_BTN_SAVE, hinst, false);
        self.btn_close = make_button(parent, "닫기", ID_BTN_CLOSE, hinst, false);
        self.apply_fonts();
        self.layout();
        self.resize_and_center();
        theme::apply_window_theme(self.hwnd, theme::is_dark());
    }

    fn apply_fonts(&self) {
        unsafe {
            set_font(self.lbl_heading, self.fonts.title);
            set_font(self.lbl_excluded, self.fonts.small);
            set_font(self.edt_excluded, self.fonts.body);
            set_font(self.btn_pick, self.fonts.body);
            set_font(self.lbl_pick_hint, self.fonts.small);
            for chk in [
                self.chk_sensitive_mask,
                self.chk_mask,
                self.chk_pause_hotkey,
            ] {
                set_font(chk, self.fonts.body);
            }
            set_font(self.lbl_words, self.fonts.small);
            set_font(self.edt_words, self.fonts.body);
            set_font(self.lbl_image_mb, self.fonts.body);
            set_font(self.cmb_image_mb, self.fonts.body);
            set_font(self.lbl_image_count, self.fonts.body);
            set_font(self.cmb_image_count, self.fonts.body);
            set_font(self.lbl_note, self.fonts.small);
            set_font(self.btn_save, self.fonts.body);
            set_font(self.btn_close, self.fonts.body);
        }
    }

    fn layout(&self) {
        place_rect(self.lbl_heading, 16, 14, 368, 20, self.dpi);
        place_rect(self.lbl_excluded, 16, 42, 368, 14, self.dpi);
        place_rect(self.edt_excluded, 12, 60, 376, 100, self.dpi);
        place_rect(self.btn_pick, 24, 166, 160, 24, self.dpi);
        place_rect(self.lbl_pick_hint, 192, 172, 184, 14, self.dpi);
        place_rect(self.chk_sensitive_mask, 24, 196, 352, 18, self.dpi);
        place_rect(self.chk_mask, 24, 218, 352, 18, self.dpi);
        place_rect(self.chk_pause_hotkey, 24, 240, 352, 18, self.dpi);
        place_rect(self.lbl_words, 24, 264, 352, 14, self.dpi);
        place_rect(self.edt_words, 12, 280, 376, 60, self.dpi);
        place_rect(self.lbl_image_mb, 24, 350, 64, 16, self.dpi);
        move_control(self.cmb_image_mb, 92, 347, 84, 200, self.dpi);
        place_rect(self.lbl_image_count, 196, 350, 72, 16, self.dpi);
        move_control(self.cmb_image_count, 272, 347, 84, 200, self.dpi);
        place_rect(self.lbl_note, 24, 378, 352, 64, self.dpi);
        place_rect(self.btn_save, 236, 452, 66, 26, self.dpi);
        place_rect(self.btn_close, 310, 452, 66, 26, self.dpi);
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

    fn commit_words(&mut self) {
        if self.hwnd.0.is_null() {
            return;
        }
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let text = get_text(self.edt_words);
        let normalized = config::parse_sensitive_words_text(&text);
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if cfg.clipboard.sensitive_words == normalized {
            return;
        }
        let mut candidate = cfg;
        candidate.clipboard.sensitive_words = normalized.clone();
        if let Err(err) = config::save(&candidate) {
            self.show_error(
                "설정 저장 실패",
                &format!("가릴 단어 목록을 저장하지 못했습니다.\n{err}"),
            );
            self.refresh_from_config();
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
        set_text(self.edt_words, &normalized.join("\r\n"));
        log::info(&format!("항상 가릴 단어 {}개 저장", normalized.len()));
    }

    fn add_excluded_app(&mut self, name: &str) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let normalized = config::normalize_excluded_apps(&[name.to_string()]);
        let Some(name) = normalized.first().cloned() else {
            return;
        };
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut list = cfg.clipboard.excluded_apps.clone();
        if !list.contains(&name) {
            list.push(name);
        }
        let list = config::normalize_excluded_apps(&list);
        let mut candidate = cfg;
        candidate.clipboard.excluded_apps = list.clone();
        if let Err(err) = config::save(&candidate) {
            self.show_error(
                "설정 저장 실패",
                &format!("제외 앱 목록을 저장하지 못했습니다.\n{err}"),
            );
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
        set_text(self.edt_excluded, &list.join("\r\n"));
        log::info(&format!("클립보드 제외 앱 {}개 저장", list.len()));
    }

    fn set_image_limits(&mut self, max_mb: Option<u32>, max_items: Option<u32>) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut candidate = cfg.clone();
        if let Some(max_mb) = max_mb {
            candidate.clipboard.image_max_mb = max_mb;
        }
        if let Some(max_items) = max_items {
            candidate.clipboard.image_max_items = max_items;
        }
        if candidate.clipboard.image_max_mb == cfg.clipboard.image_max_mb
            && candidate.clipboard.image_max_items == cfg.clipboard.image_max_items
        {
            return;
        }
        if let Err(err) = config::save(&candidate) {
            self.show_error(
                "설정 저장 실패",
                &format!("설정을 저장하지 못했습니다.\n{err}"),
            );
            self.refresh_from_config();
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
        log::info(&format!(
            "클립보드 이미지 설정: 최대 {} MB, 최대 {}개 보관",
            max_mb.unwrap_or(cfg.clipboard.image_max_mb),
            max_items.unwrap_or(cfg.clipboard.image_max_items)
        ));
        if let Some(main) = shared.hwnd() {
            unsafe {
                let _ = PostMessageW(
                    Some(main),
                    crate::app::WM_APP_CLIPBOARD_SYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    fn set_mask_sensitive(&mut self, want: bool) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if cfg.clipboard.mask_sensitive == want {
            return;
        }
        let mut candidate = cfg;
        candidate.clipboard.mask_sensitive = want;
        if let Err(err) = config::save(&candidate) {
            set_check(self.chk_sensitive_mask, !want);
            self.show_error(
                "설정 저장 실패",
                &format!("설정을 저장하지 못했습니다.\n{err}"),
            );
            return;
        }
        *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate;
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

    fn commit_all(&mut self) {
        self.commit_excluded_apps();
        self.commit_words();
    }

    fn on_command(&mut self, wparam: WPARAM) {
        let id = wparam.0 & 0xFFFF;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
        match id {
            ID_EDIT_EXCLUDED if code == EN_KILLFOCUS => self.commit_excluded_apps(),
            ID_EDIT_WORDS if code == EN_KILLFOCUS => self.commit_words(),
            ID_CMB_IMAGE_MB if code == CBN_SELCHANGE => {
                if let Some(v) = combo_selected_value(
                    self.cmb_image_mb,
                    &crate::config::CLIPBOARD_IMAGE_MB_OPTIONS,
                ) {
                    self.set_image_limits(Some(v), None);
                }
            }
            ID_CMB_IMAGE_COUNT if code == CBN_SELCHANGE => {
                if let Some(v) = combo_selected_value(
                    self.cmb_image_count,
                    &crate::config::CLIPBOARD_IMAGE_COUNT_OPTIONS,
                ) {
                    self.set_image_limits(None, Some(v));
                }
            }
            ID_BTN_PICK if code == BN_CLICKED => {
                if let Some(name) = super::app_picker::pick_running_app(self.hwnd) {
                    self.add_excluded_app(&name);
                }
                unsafe {
                    let _ = SetFocus(Some(self.edt_excluded));
                }
            }
            ID_CHK_SENSITIVE_MASK if code == BN_CLICKED => {
                let want = is_checked(self.chk_sensitive_mask);
                self.set_mask_sensitive(want);
            }
            ID_CHK_MASK if code == BN_CLICKED => {
                let want = is_checked(self.chk_mask);
                self.set_mask_financial(want);
            }
            ID_CHK_PAUSE_HOTKEY if code == BN_CLICKED => {
                let want = is_checked(self.chk_pause_hotkey);
                self.set_pause_hotkey_enabled(want);
            }
            ID_BTN_SAVE if code == BN_CLICKED => self.commit_all(),
            ID_BTN_CLOSE if code == BN_CLICKED => {
                self.commit_all();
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
                pw.commit_all();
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
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, theme::bg());
                SetTextColor(hdc, theme::text());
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
