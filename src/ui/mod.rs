//! Win32 UI: controls, layout, pages and GDI drawing.

pub mod advanced;
pub use app_picker::pick_running_app;
mod app_picker;
mod clipboard_protect;
mod clipboard_window;
mod controls;
mod format;
mod hotkey_window;
mod log_window;
mod meter;
mod trend;
mod visual;

pub use clipboard_protect::ClipboardProtectWindow;
pub use clipboard_window::ClipboardWindow;
pub use hotkey_window::HotkeyWindow;
pub use log_window::LogWindow;

pub use controls::{
    combo_selected_value, enable_window, focus_next_control, is_checked, set_check,
    set_combo_by_value, set_text,
};
use controls::{
    current_hinstance, get_text, make_button, make_checkbox, make_combo, make_edit, make_font,
    make_group, make_label, make_multiline_edit, move_control, place_rect, set_font, show_control,
};
pub use format::*;
use meter::meter_wndproc;

use crate::app::App;
use crate::config::{
    CACHE_MIN_OPTIONS, CLIPBOARD_MAX_ITEMS_OPTIONS, CLIPBOARD_RETENTION_OPTIONS, Config,
    DEFAULT_CLIPBOARD_HOTKEY, FREE_MAX_OPTIONS, INTERVAL_OPTIONS, KEEP_AWAKE_DURATION_OPTIONS,
    LATE_NIGHT_KELVIN_OPTIONS, NIGHT_HOUR_OPTIONS, NIGHT_KELVIN_OPTIONS, NIGHT_TRANSITION_OPTIONS,
    NightScheduleMode, PERCENT_OPTIONS, ThemeMode, TrayClickAction,
};
use crate::history::{self, CleanHistory};
use crate::memory::Metrics;
use crate::theme;
use crate::updater::{UpdateState, current_version};
use crate::util::{format_int, format_percent, wide};
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, EndPaint,
    FF_DONTCARE, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, FillRect, HBRUSH, HDC, HFONT, HGDIOBJ,
    InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_NULL, RoundRect, SRCCOPY, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{
    SS_CENTER, SS_LEFT, SS_NOPREFIX, SS_RIGHT, STATIC_STYLES,
};
use windows::Win32::UI::Controls::{
    BST_CHECKED, BST_UNCHECKED, DRAWITEMSTRUCT, LVCF_FMT, LVCF_TEXT, LVCF_WIDTH, LVCFMT_LEFT,
    LVCOLUMNW, LVIF_TEXT, LVITEMW, LVM_DELETEALLITEMS, LVM_INSERTCOLUMNW, LVM_INSERTITEMW,
    LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMTEXTW, LVS_EX_FULLROWSELECT,
    LVS_NOSORTHEADER, LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, ODS_SELECTED, WC_LISTVIEWW,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, IsWindowEnabled, SetFocus,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_GROUPBOX, BS_OWNERDRAW, BS_PUSHBUTTON,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW,
    ES_AUTOHSCROLL, GW_CHILD, GW_HWNDNEXT, GWL_STYLE, GWLP_USERDATA, GetClientRect, GetParent,
    GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, HMENU, IDC_ARROW,
    IsWindowVisible, LoadCursorW, MoveWindow, RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetWindowPos, SetWindowTextW, ShowWindow,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_ERASEBKGND, WM_PAINT, WM_SETFONT, WNDCLASSEXW, WS_BORDER,
    WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL,
};
use windows::core::{PCWSTR, PWSTR, w};

const LOGICAL_WIDTH: i32 = 400;
const LOGICAL_HEIGHT: i32 = 448;

pub const ID_NAV_HOME: usize = 100;
pub const ID_NAV_SETTINGS: usize = 101;
const ID_METER: usize = 102;
pub const ID_BTN_CLEAN: usize = 103;
pub const ID_NAV_HISTORY: usize = 104;
const ID_HISTORY_LIST: usize = 105;
pub const ID_BTN_HISTORY_CLEAR: usize = 106;
const ID_TREND: usize = 107;
pub const ID_NAV_NIGHT: usize = 108;
pub const ID_NAV_TOOLS: usize = 109;

pub const ID_CHK_PHYSICAL: usize = 200;
pub const ID_CMB_PHYSICAL: usize = 201;
pub const ID_CHK_PAGEFILE: usize = 202;
pub const ID_CMB_PAGEFILE: usize = 203;
pub const ID_CHK_WORKING_SET: usize = 204;
pub const ID_CMB_WORKING_SET: usize = 205;
pub const ID_CHK_INTERVAL: usize = 206;
pub const ID_CMB_INTERVAL: usize = 207;
pub const ID_CHK_CACHE_PURGE: usize = 208;
pub const ID_CMB_CACHE_MIN: usize = 209;
pub const ID_CMB_FREE_MAX: usize = 210;
pub const ID_CHK_FULLSCREEN: usize = 211;

pub const ID_CHK_FILE_CACHE: usize = 300;
pub const ID_CHK_WS_TARGET: usize = 301;
pub const ID_CHK_STANDBY_LOW: usize = 302;
pub const ID_CHK_REGISTRY: usize = 303;
pub const ID_CHK_COMBINE: usize = 304;
pub const ID_CHK_STANDBY_LIST: usize = 305;
pub const ID_CHK_MODIFIED: usize = 306;

pub const ID_CMB_TRAY_CLICK: usize = 405;
pub const ID_CHK_AUTOSTART: usize = 401;
pub const ID_CHK_AUTO_UPDATE: usize = 402;
pub const ID_BTN_UPDATE: usize = 403;
pub const ID_BTN_DEFAULTS: usize = 404;
pub const ID_CHK_HOTKEY: usize = 406;
pub const ID_BTN_HOTKEYS: usize = 407;
pub const ID_BTN_THEME: usize = 408;

pub const ID_CHK_NIGHT_ENABLED: usize = 500;
pub const ID_CMB_NIGHT_KELVIN: usize = 501;
pub const ID_CMB_NIGHT_START: usize = 502;
pub const ID_CMB_NIGHT_END: usize = 503;
pub const ID_CMB_NIGHT_TRANSITION: usize = 504;
pub const ID_CMB_NIGHT_MODE: usize = 505;
pub const ID_EDIT_NIGHT_LAT: usize = 506;
pub const ID_EDIT_NIGHT_LON: usize = 507;
pub const ID_CMB_LATE_KELVIN: usize = 508;
pub const ID_CHK_NIGHT_FULLSCREEN: usize = 509;
pub const ID_CHK_NIGHT_PAUSE_HOTKEY: usize = 510;

pub const ID_CHK_KEEP_AWAKE: usize = 600;
pub const ID_CHK_KEEP_DISPLAY: usize = 601;
pub const ID_CMB_KEEP_DURATION: usize = 602;
pub const ID_CHK_KEEP_BATTERY: usize = 603;

pub const ID_CHK_CLIPBOARD: usize = 700;
pub const ID_CHK_CLIPBOARD_PAUSE: usize = 701;
pub const ID_BTN_CLIPBOARD_OPEN: usize = 702;
pub const ID_CMB_CLIPBOARD_RETENTION: usize = 703;
pub const ID_CMB_CLIPBOARD_MAX: usize = 704;
pub const ID_CHK_CLIPBOARD_HOTKEY: usize = 705;
pub const ID_BTN_CLIPBOARD_PROTECT: usize = 706;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    Widget,
    Search,
    Smart,
    Displays,
    Stats,
    #[default]
    Home,
    History,
    Night,
    Tools,
    Settings,
}

#[derive(Clone, Copy, Default)]
pub struct Fonts {
    pub title: HFONT,
    pub group: HFONT,
    pub body: HFONT,
    pub small: HFONT,
    pub button: HFONT,
    pub big: HFONT,
    pub nav: HFONT,
}

impl Fonts {
    fn create(dpi: u32) -> Self {
        Self {
            title: make_font(14, FW_BOLD.0 as i32, dpi),
            group: make_font(12, FW_SEMIBOLD.0 as i32, dpi),
            body: make_font(11, FW_NORMAL.0 as i32, dpi),
            small: make_font(10, FW_NORMAL.0 as i32, dpi),
            button: make_font(14, FW_BOLD.0 as i32, dpi),
            big: make_font(34, FW_BOLD.0 as i32, dpi),
            nav: make_font(12, FW_BOLD.0 as i32, dpi),
        }
    }

    fn delete(&self) {
        unsafe {
            for font in [
                self.title,
                self.group,
                self.body,
                self.small,
                self.button,
                self.big,
                self.nav,
            ] {
                if !font.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(font.0));
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Ui {
    pub animation: Option<(std::time::Instant, u64, String)>,
    font_dpi: u32,
    nav_smart: HWND,
    pub advanced: advanced::Advanced,
    pub hwnd: HWND,
    pub dpi: u32,
    pub fonts: Fonts,
    pub bg_brush: HBRUSH,
    pub page: Page,

    pub nav_home: HWND,
    pub nav_history: HWND,
    pub nav_night: HWND,
    pub nav_tools: HWND,
    pub nav_settings: HWND,

    history_summary: HWND,
    history_list: HWND,
    btn_history_clear: HWND,

    meter: HWND,
    trend: HWND,
    home_heading: HWND,
    admin_label: HWND,

    btn_clean: HWND,
    last_report: HWND,
    tray_hint: HWND,

    pub(crate) pause_label: HWND,

    night_heading: HWND,
    grp_night: HWND,
    pub chk_night_enabled: HWND,
    lbl_night_mode: HWND,
    cmb_night_mode: HWND,
    lbl_night_kelvin: HWND,
    cmb_night_kelvin: HWND,
    lbl_late_kelvin: HWND,
    cmb_late_kelvin: HWND,
    lbl_night_start: HWND,
    cmb_night_start: HWND,
    lbl_night_end: HWND,
    cmb_night_end: HWND,
    lbl_night_transition: HWND,
    cmb_night_transition: HWND,
    lbl_night_lat: HWND,
    edt_night_lat: HWND,
    lbl_night_lon: HWND,
    edt_night_lon: HWND,
    lbl_night_note: HWND,
    lbl_night_note2: HWND,
    lbl_night_note3: HWND,
    grp_night_pause: HWND,
    pub chk_night_fullscreen: HWND,
    pub chk_night_pause_hotkey: HWND,

    tools_heading: HWND,
    grp_keep_awake: HWND,
    pub chk_keep_awake: HWND,
    pub chk_keep_display: HWND,
    lbl_keep_duration: HWND,
    cmb_keep_duration: HWND,
    pub chk_keep_battery: HWND,
    lbl_keep_note: HWND,
    lbl_keep_status: HWND,

    grp_clipboard: HWND,
    pub chk_clipboard: HWND,
    pub btn_clipboard_open: HWND,
    pub btn_clipboard_protect: HWND,
    pub chk_clipboard_pause: HWND,
    pub chk_clipboard_hotkey: HWND,
    lbl_clipboard_retention: HWND,
    cmb_clipboard_retention: HWND,
    lbl_clipboard_max: HWND,
    cmb_clipboard_max: HWND,
    lbl_clipboard_note: HWND,
    lbl_clipboard_status: HWND,

    grp_auto: HWND,
    grp_targets: HWND,
    grp_general: HWND,

    pub chk_physical: HWND,
    cmb_physical: HWND,
    lbl_physical_suffix: HWND,
    pub chk_pagefile: HWND,
    cmb_pagefile: HWND,
    lbl_pagefile_suffix: HWND,
    pub chk_working_set: HWND,
    cmb_working_set: HWND,
    lbl_working_set_suffix: HWND,
    pub chk_interval: HWND,
    cmb_interval: HWND,
    lbl_interval_suffix: HWND,
    pub chk_cache_purge: HWND,
    lbl_cache_prefix: HWND,
    cmb_cache_min: HWND,
    lbl_cache_mid: HWND,
    cmb_free_max: HWND,
    pub chk_fullscreen: HWND,

    pub chk_file_cache: HWND,
    pub chk_ws_target: HWND,
    pub chk_standby_low: HWND,
    pub chk_registry: HWND,
    pub chk_combine: HWND,
    pub chk_standby_list: HWND,
    pub chk_modified: HWND,
    lbl_targets_note: HWND,

    lbl_tray_click: HWND,
    cmb_tray_click: HWND,
    pub chk_autostart: HWND,
    pub chk_auto_update: HWND,
    pub chk_hotkey: HWND,
    btn_hotkeys: HWND,
    btn_theme: HWND,
    lbl_version: HWND,
    btn_update: HWND,
    btn_defaults: HWND,
    lbl_update_status: HWND,
}

impl Drop for Ui {
    fn drop(&mut self) {
        self.fonts.delete();
        if !self.bg_brush.0.is_null() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.bg_brush.0));
            }
        }
    }
}

pub fn main_window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(
        windows::Win32::UI::WindowsAndMessaging::WS_THICKFRAME.0
            | WS_OVERLAPPED.0
            | WS_CAPTION.0
            | WS_SYSMENU.0
            | WS_MINIMIZEBOX.0,
    )
}

pub fn register_classes(hinst: HINSTANCE) {
    unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(meter_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearMeter"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
        let trend_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(trend::trend_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearTrend"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&trend_wc);
        let clipboard_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(clipboard_window::clipboard_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearClipboard"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&clipboard_wc);
        let hotkeys_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(hotkey_window::hotkey_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearHotkeys"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&hotkeys_wc);
        let protect_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(clipboard_protect::protect_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearClipProtect"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&protect_wc);
        let picker_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(app_picker::picker_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearAppPicker"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&picker_wc);
        let log_wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(log_window::log_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: w!("DalbearLogViewer"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&log_wc);
    }
}

fn create_history_list(parent: HWND, hinst: HINSTANCE, dpi: u32) -> HWND {
    let style = WS_CHILD
        | WS_VISIBLE
        | WS_BORDER
        | WS_TABSTOP
        | WINDOW_STYLE(LVS_REPORT | LVS_SINGLESEL | LVS_NOSORTHEADER | LVS_SHOWSELALWAYS);
    let list = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WC_LISTVIEWW,
            PCWSTR::null(),
            style,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(ID_HISTORY_LIST as *mut c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };
    unsafe {
        SendMessageW(
            list,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            Some(WPARAM(LVS_EX_FULLROWSELECT as usize)),
            Some(LPARAM(LVS_EX_FULLROWSELECT as isize)),
        );
        let titles = ["시각", "유형", "확보", "상세"];
        let widths = history_column_widths(dpi);
        for (index, title) in titles.iter().enumerate() {
            let mut title_w = wide(title);
            let column = LVCOLUMNW {
                mask: LVCF_FMT | LVCF_TEXT | LVCF_WIDTH,
                fmt: LVCFMT_LEFT,
                cx: widths[index],
                pszText: PWSTR(title_w.as_mut_ptr()),
                cchTextMax: title_w.len() as i32,
                ..Default::default()
            };
            SendMessageW(
                list,
                LVM_INSERTCOLUMNW,
                Some(WPARAM(index)),
                Some(LPARAM(&column as *const LVCOLUMNW as isize)),
            );
        }
    }
    list
}

pub fn create(parent: HWND) -> Ui {
    let hinst = current_hinstance();
    let dpi = get_dpi(parent);
    let bg_brush = unsafe { CreateSolidBrush(theme::bg()) };

    let percent_items: Vec<String> = PERCENT_OPTIONS.iter().map(|v| format!("{v}%")).collect();
    let interval_items: Vec<String> = INTERVAL_OPTIONS.iter().map(|v| format!("{v}분")).collect();
    let cache_min_items: Vec<String> = CACHE_MIN_OPTIONS
        .iter()
        .map(|v| format!("{v} MB"))
        .collect();
    let free_max_items: Vec<String> = FREE_MAX_OPTIONS.iter().map(|v| format!("{v} MB")).collect();
    let tray_click_items: Vec<String> = ["바로 정리", "창 열기", "아무 동작 안 함"]
        .into_iter()
        .map(String::from)
        .collect();
    let night_kelvin_items: Vec<String> = NIGHT_KELVIN_OPTIONS
        .iter()
        .map(|v| format!("{v}K"))
        .collect();
    let night_hour_items: Vec<String> = NIGHT_HOUR_OPTIONS
        .iter()
        .map(|m| format!("{:02}:{:02}", m / 60, m % 60))
        .collect();
    let night_transition_items: Vec<String> = NIGHT_TRANSITION_OPTIONS
        .iter()
        .map(|m| {
            if *m == 0 {
                "없음".to_string()
            } else {
                format!("{m}분")
            }
        })
        .collect();
    let night_mode_items: Vec<String> = ["고정 시간", "일몰~일출 자동"]
        .into_iter()
        .map(String::from)
        .collect();
    let late_night_kelvin_items: Vec<String> = LATE_NIGHT_KELVIN_OPTIONS
        .iter()
        .map(|v| format!("{v}K"))
        .collect();
    let keep_duration_items: Vec<String> = KEEP_AWAKE_DURATION_OPTIONS
        .iter()
        .map(|m| match *m {
            0 => "무기한".to_string(),
            60 => "1시간".to_string(),
            120 => "2시간".to_string(),
            240 => "4시간".to_string(),
            480 => "8시간".to_string(),
            v => format!("{v}분"),
        })
        .collect();
    let clipboard_retention_items: Vec<String> = CLIPBOARD_RETENTION_OPTIONS
        .iter()
        .map(|d| {
            if *d == 0 {
                "무기한".to_string()
            } else {
                format!("{d}일")
            }
        })
        .collect();
    let clipboard_max_items: Vec<String> = CLIPBOARD_MAX_ITEMS_OPTIONS
        .iter()
        .map(|n| format!("{}개", format_int(*n as u64)))
        .collect();

    let meter = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("DalbearMeter"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(ID_METER as *mut c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };

    let trend = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("DalbearTrend"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(ID_TREND as *mut c_void)),
            Some(hinst),
            None,
        )
        .unwrap_or_default()
    };

    let mut ui = Ui {
        animation: None,
        font_dpi: dpi,
        nav_smart: make_button(parent, "스마트", advanced::SMART, hinst, true),
        advanced: advanced::Advanced::new(parent, hinst),
        hwnd: parent,
        dpi,
        fonts: Fonts::create(dpi),
        bg_brush,
        page: Page::Home,

        nav_home: make_button(parent, "홈", ID_NAV_HOME, hinst, true),
        nav_history: make_button(parent, "기록", ID_NAV_HISTORY, hinst, true),
        nav_night: make_button(parent, "야간", ID_NAV_NIGHT, hinst, true),
        nav_tools: make_button(parent, "도구", ID_NAV_TOOLS, hinst, true),
        nav_settings: make_button(parent, "설정", ID_NAV_SETTINGS, hinst, true),

        history_summary: make_label(parent, "정리 기록이 아직 없습니다", SS_CENTER, hinst),
        history_list: create_history_list(parent, hinst, dpi),
        btn_history_clear: make_button(parent, "기록 지우기", ID_BTN_HISTORY_CLEAR, hinst, true),

        meter,
        trend,
        home_heading: make_label(parent, "메모리 사용량", SS_LEFT, hinst),
        admin_label: make_label(parent, "관리자 권한", SS_RIGHT, hinst),
        btn_clean: make_button(parent, "정리하기", ID_BTN_CLEAN, hinst, true),
        last_report: make_label(parent, "아직 정리 기록이 없습니다", SS_CENTER, hinst),
        tray_hint: make_label(
            parent,
            tray_hint_text(TrayClickAction::Clean),
            SS_CENTER,
            hinst,
        ),
        pause_label: make_label(parent, "", SS_CENTER, hinst),

        night_heading: make_label(parent, "야간 색온도", SS_LEFT, hinst),
        grp_night: make_group(parent, "시간 기반 색온도", hinst),
        chk_night_enabled: make_checkbox(
            parent,
            "야간 색온도 자동 조절 사용",
            ID_CHK_NIGHT_ENABLED,
            hinst,
        ),
        lbl_night_mode: make_label(parent, "일정 방식", SS_LEFT, hinst),
        cmb_night_mode: make_combo(parent, ID_CMB_NIGHT_MODE, &night_mode_items, hinst),
        lbl_night_kelvin: make_label(parent, "저녁 색온도", SS_LEFT, hinst),
        cmb_night_kelvin: make_combo(parent, ID_CMB_NIGHT_KELVIN, &night_kelvin_items, hinst),
        lbl_late_kelvin: make_label(parent, "심야 색온도", SS_LEFT, hinst),
        cmb_late_kelvin: make_combo(parent, ID_CMB_LATE_KELVIN, &late_night_kelvin_items, hinst),
        lbl_night_start: make_label(parent, "시작 시각", SS_LEFT, hinst),
        cmb_night_start: make_combo(parent, ID_CMB_NIGHT_START, &night_hour_items, hinst),
        lbl_night_end: make_label(parent, "종료 시각", SS_LEFT, hinst),
        cmb_night_end: make_combo(parent, ID_CMB_NIGHT_END, &night_hour_items, hinst),
        lbl_night_transition: make_label(parent, "전환 시간", SS_LEFT, hinst),
        cmb_night_transition: make_combo(
            parent,
            ID_CMB_NIGHT_TRANSITION,
            &night_transition_items,
            hinst,
        ),
        lbl_night_lat: make_label(parent, "위도", SS_LEFT, hinst),
        edt_night_lat: make_edit(parent, "37.5665", ID_EDIT_NIGHT_LAT, hinst),
        lbl_night_lon: make_label(parent, "경도", SS_LEFT, hinst),
        edt_night_lon: make_edit(parent, "126.9780", ID_EDIT_NIGHT_LON, hinst),
        lbl_night_note: make_label(
            parent,
            "시작 시각부터 전환 시간 동안 저녁 색온도로 변하고, 밤 동안 심야 색온도로 서서히 깊어집니다.\n종료 시각 전 전환 시간 동안 원래 색으로 돌아오며, 일몰~일출 자동은 위도·경도로 계산합니다(극지방은 고정 시간).",
            SS_LEFT,
            hinst,
        ),
        lbl_night_note2: make_label(
            parent,
            "숫자가 낮을수록 더 따뜻한 색입니다.\n낮 시간대·기능 끄기·종료 시 원래 화면 색으로 복원됩니다.",
            SS_LEFT,
            hinst,
        ),
        lbl_night_note3: make_label(
            parent,
            "일부 원격 데스크톱·그래픽 드라이버 환경에서는 적용되지 않을 수 있습니다.",
            SS_LEFT,
            hinst,
        ),
        grp_night_pause: make_group(parent, "전체 화면·일시정지", hinst),
        chk_night_fullscreen: make_checkbox(
            parent,
            "전체 화면 게임에서는 야간 색온도 일시 해제",
            ID_CHK_NIGHT_FULLSCREEN,
            hinst,
        ),
        chk_night_pause_hotkey: make_checkbox(
            parent,
            &night_pause_hotkey_text("Ctrl+Alt+N"),
            ID_CHK_NIGHT_PAUSE_HOTKEY,
            hinst,
        ),

        tools_heading: make_label(parent, "도구", SS_LEFT, hinst),
        grp_keep_awake: make_group(parent, "절전·화면 꺼짐 방지", hinst),
        chk_keep_awake: make_checkbox(parent, "PC 절전 방지 사용", ID_CHK_KEEP_AWAKE, hinst),
        chk_keep_display: make_checkbox(
            parent,
            "화면 꺼짐도 방지 (화면 켜짐 유지)",
            ID_CHK_KEEP_DISPLAY,
            hinst,
        ),
        lbl_keep_duration: make_label(parent, "유지 시간", SS_LEFT, hinst),
        cmb_keep_duration: make_combo(parent, ID_CMB_KEEP_DURATION, &keep_duration_items, hinst),
        chk_keep_battery: make_checkbox(
            parent,
            "배터리 사용 시 자동 해제",
            ID_CHK_KEEP_BATTERY,
            hinst,
        ),
        lbl_keep_note: make_label(
            parent,
            "절전 방지 중에는 시스템이 절전 모드로 들어가지 않습니다.\n화면 꺼짐 방지 옵션을 켜면 화면도 켜진 상태로 유지됩니다.",
            SS_LEFT,
            hinst,
        ),
        lbl_keep_status: make_label(parent, "현재: 꺼짐", SS_LEFT, hinst),

        grp_clipboard: make_group(parent, "클립보드 히스토리", hinst),
        chk_clipboard: make_checkbox(parent, "클립보드 히스토리 사용", ID_CHK_CLIPBOARD, hinst),
        btn_clipboard_open: make_button(parent, "기록 열기", ID_BTN_CLIPBOARD_OPEN, hinst, true),
        btn_clipboard_protect: make_button(
            parent,
            "보호 설정",
            ID_BTN_CLIPBOARD_PROTECT,
            hinst,
            true,
        ),
        chk_clipboard_pause: make_checkbox(parent, "기록 일시 정지", ID_CHK_CLIPBOARD_PAUSE, hinst),
        chk_clipboard_hotkey: make_checkbox(
            parent,
            "단축키로 열기",
            ID_CHK_CLIPBOARD_HOTKEY,
            hinst,
        ),
        lbl_clipboard_retention: make_label(parent, "보관 기간", SS_LEFT, hinst),
        cmb_clipboard_retention: make_combo(
            parent,
            ID_CMB_CLIPBOARD_RETENTION,
            &clipboard_retention_items,
            hinst,
        ),
        lbl_clipboard_max: make_label(parent, "최대 개수", SS_LEFT, hinst),
        cmb_clipboard_max: make_combo(parent, ID_CMB_CLIPBOARD_MAX, &clipboard_max_items, hinst),
        lbl_clipboard_note: make_label(
            parent,
            &clipboard_note_text(&DEFAULT_CLIPBOARD_HOTKEY.label()),
            SS_LEFT,
            hinst,
        ),
        lbl_clipboard_status: make_label(parent, "현재: 꺼짐 · 기록 0개", SS_LEFT, hinst),

        grp_auto: make_group(parent, "자동 정리", hinst),
        grp_targets: make_group(parent, "정리 항목", hinst),
        grp_general: make_group(parent, "일반", hinst),

        chk_physical: make_checkbox(parent, "실제 메모리", ID_CHK_PHYSICAL, hinst),
        cmb_physical: make_combo(parent, ID_CMB_PHYSICAL, &percent_items, hinst),
        lbl_physical_suffix: make_label(parent, "% 초과 시 정리", SS_LEFT, hinst),
        chk_pagefile: make_checkbox(parent, "가상 메모리", ID_CHK_PAGEFILE, hinst),
        cmb_pagefile: make_combo(parent, ID_CMB_PAGEFILE, &percent_items, hinst),
        lbl_pagefile_suffix: make_label(parent, "% 초과 시 정리", SS_LEFT, hinst),
        chk_working_set: make_checkbox(parent, "워킹 셋", ID_CHK_WORKING_SET, hinst),
        cmb_working_set: make_combo(parent, ID_CMB_WORKING_SET, &percent_items, hinst),
        lbl_working_set_suffix: make_label(parent, "% 초과 시 정리", SS_LEFT, hinst),
        chk_interval: make_checkbox(parent, "시간 간격", ID_CHK_INTERVAL, hinst),
        cmb_interval: make_combo(parent, ID_CMB_INTERVAL, &interval_items, hinst),
        lbl_interval_suffix: make_label(parent, "분마다 정리", SS_LEFT, hinst),
        chk_cache_purge: make_checkbox(parent, "게임 끊김 예방", ID_CHK_CACHE_PURGE, hinst),
        lbl_cache_prefix: make_label(parent, "캐시 ≥", SS_LEFT, hinst),
        cmb_cache_min: make_combo(parent, ID_CMB_CACHE_MIN, &cache_min_items, hinst),
        lbl_cache_mid: make_label(parent, "여유 <", SS_LEFT, hinst),
        cmb_free_max: make_combo(parent, ID_CMB_FREE_MAX, &free_max_items, hinst),
        chk_fullscreen: make_checkbox(
            parent,
            "전체 화면(게임·영상)에서는 자동 정리 건너뛰기",
            ID_CHK_FULLSCREEN,
            hinst,
        ),

        chk_file_cache: make_checkbox(parent, "파일 캐시", ID_CHK_FILE_CACHE, hinst),
        chk_ws_target: make_checkbox(parent, "워킹 셋", ID_CHK_WS_TARGET, hinst),
        chk_standby_low: make_checkbox(parent, "스탠바이 목록(저우선)", ID_CHK_STANDBY_LOW, hinst),
        chk_registry: make_checkbox(parent, "레지스트리 캐시", ID_CHK_REGISTRY, hinst),
        chk_combine: make_checkbox(parent, "메모리 병합", ID_CHK_COMBINE, hinst),
        chk_standby_list: make_checkbox(parent, "스탠바이 목록 *", ID_CHK_STANDBY_LIST, hinst),
        chk_modified: make_checkbox(parent, "수정된 페이지 목록 *", ID_CHK_MODIFIED, hinst),
        lbl_targets_note: make_label(
            parent,
            "* 표시 항목은 전체 캐시를 비워 앱이 느려질 수 있습니다.",
            SS_LEFT,
            hinst,
        ),

        lbl_tray_click: make_label(parent, "트레이 아이콘 클릭 시", SS_LEFT, hinst),
        cmb_tray_click: make_combo(parent, ID_CMB_TRAY_CLICK, &tray_click_items, hinst),
        chk_autostart: make_checkbox(parent, "Windows 시작 시 실행", ID_CHK_AUTOSTART, hinst),
        chk_auto_update: make_checkbox(parent, "업데이트 자동 확인", ID_CHK_AUTO_UPDATE, hinst),
        chk_hotkey: make_checkbox(parent, "전역 단축키로 즉시 정리", ID_CHK_HOTKEY, hinst),
        btn_hotkeys: make_button(parent, "단축키 변경", ID_BTN_HOTKEYS, hinst, true),
        btn_theme: make_button(parent, "테마: 시스템", ID_BTN_THEME, hinst, true),
        lbl_version: make_label(
            parent,
            &format!("버전 v{}", current_version()),
            SS_LEFT,
            hinst,
        ),
        btn_update: make_button(parent, "업데이트 확인", ID_BTN_UPDATE, hinst, true),
        btn_defaults: make_button(parent, "기본값으로", ID_BTN_DEFAULTS, hinst, true),
        lbl_update_status: make_label(parent, &UpdateState::Idle.status_text(), SS_LEFT, hinst),
    };

    ui.apply_fonts();
    ui.set_page(Page::Home);
    ui
}

impl Ui {
    fn apply_fonts(&self) {
        self.advanced.fonts(&self.fonts);
        unsafe {
            set_font(self.nav_smart, self.fonts.nav);
            set_font(self.nav_home, self.fonts.nav);
            set_font(self.nav_history, self.fonts.nav);
            set_font(self.nav_night, self.fonts.nav);
            set_font(self.nav_tools, self.fonts.nav);
            set_font(self.nav_settings, self.fonts.nav);
            set_font(self.history_summary, self.fonts.body);
            set_font(self.history_list, self.fonts.body);
            set_font(self.btn_history_clear, self.fonts.body);
            set_font(self.home_heading, self.fonts.title);
            set_font(self.admin_label, self.fonts.small);

            set_font(self.btn_clean, self.fonts.button);
            set_font(self.last_report, self.fonts.body);
            set_font(self.tray_hint, self.fonts.small);

            set_font(self.pause_label, self.fonts.small);

            set_font(self.night_heading, self.fonts.title);
            set_font(self.grp_night, self.fonts.group);
            set_font(self.chk_night_enabled, self.fonts.body);
            for cmb in [
                self.cmb_night_mode,
                self.cmb_night_kelvin,
                self.cmb_late_kelvin,
                self.cmb_night_start,
                self.cmb_night_end,
                self.cmb_night_transition,
            ] {
                set_font(cmb, self.fonts.body);
            }
            for edit in [self.edt_night_lat, self.edt_night_lon] {
                set_font(edit, self.fonts.body);
            }
            for label in [
                self.lbl_night_mode,
                self.lbl_night_kelvin,
                self.lbl_late_kelvin,
                self.lbl_night_start,
                self.lbl_night_end,
                self.lbl_night_transition,
                self.lbl_night_lat,
                self.lbl_night_lon,
            ] {
                set_font(label, self.fonts.body);
            }
            for label in [
                self.lbl_night_note,
                self.lbl_night_note2,
                self.lbl_night_note3,
            ] {
                set_font(label, self.fonts.small);
            }
            set_font(self.grp_night_pause, self.fonts.group);
            set_font(self.chk_night_fullscreen, self.fonts.body);
            set_font(self.chk_night_pause_hotkey, self.fonts.body);

            set_font(self.tools_heading, self.fonts.title);
            set_font(self.grp_keep_awake, self.fonts.group);
            set_font(self.chk_keep_awake, self.fonts.body);
            set_font(self.chk_keep_display, self.fonts.body);
            set_font(self.chk_keep_battery, self.fonts.body);
            set_font(self.cmb_keep_duration, self.fonts.body);
            set_font(self.lbl_keep_duration, self.fonts.body);
            set_font(self.lbl_keep_note, self.fonts.small);
            set_font(self.lbl_keep_status, self.fonts.body);

            set_font(self.grp_clipboard, self.fonts.group);
            for chk in [
                self.chk_clipboard,
                self.chk_clipboard_pause,
                self.chk_clipboard_hotkey,
            ] {
                set_font(chk, self.fonts.body);
            }
            for cmb in [self.cmb_clipboard_retention, self.cmb_clipboard_max] {
                set_font(cmb, self.fonts.body);
            }
            for label in [
                self.lbl_clipboard_retention,
                self.lbl_clipboard_max,
                self.lbl_clipboard_status,
            ] {
                set_font(label, self.fonts.body);
            }
            set_font(self.btn_clipboard_open, self.fonts.body);
            set_font(self.btn_clipboard_protect, self.fonts.body);
            set_font(self.lbl_clipboard_note, self.fonts.small);

            for group in [self.grp_auto, self.grp_targets, self.grp_general] {
                set_font(group, self.fonts.group);
            }
            for chk in [
                self.chk_physical,
                self.chk_pagefile,
                self.chk_working_set,
                self.chk_interval,
                self.chk_cache_purge,
                self.chk_fullscreen,
                self.chk_file_cache,
                self.chk_ws_target,
                self.chk_standby_low,
                self.chk_registry,
                self.chk_combine,
                self.chk_standby_list,
                self.chk_modified,
                self.chk_autostart,
                self.chk_auto_update,
                self.chk_hotkey,
            ] {
                set_font(chk, self.fonts.body);
            }
            for cmb in [
                self.cmb_physical,
                self.cmb_pagefile,
                self.cmb_working_set,
                self.cmb_interval,
                self.cmb_cache_min,
                self.cmb_free_max,
                self.cmb_tray_click,
            ] {
                set_font(cmb, self.fonts.body);
            }
            for label in [
                self.lbl_physical_suffix,
                self.lbl_pagefile_suffix,
                self.lbl_working_set_suffix,
                self.lbl_interval_suffix,
                self.lbl_cache_prefix,
                self.lbl_cache_mid,
                self.lbl_tray_click,
            ] {
                set_font(label, self.fonts.body);
            }
            set_font(self.lbl_targets_note, self.fonts.small);
            set_font(self.lbl_version, self.fonts.small);
            set_font(self.btn_update, self.fonts.body);
            set_font(self.btn_hotkeys, self.fonts.body);
            set_font(self.btn_theme, self.fonts.body);
            set_font(self.btn_defaults, self.fonts.body);
            set_font(self.lbl_update_status, self.fonts.small);
        }
    }

    pub fn apply_config(&self, cfg: &Config) {
        let a = &cfg.auto_clean;
        set_check(self.chk_physical, a.physical_percent_enabled);
        set_combo_by_value(self.cmb_physical, &PERCENT_OPTIONS, a.physical_percent);
        set_check(self.chk_pagefile, a.pagefile_percent_enabled);
        set_combo_by_value(self.cmb_pagefile, &PERCENT_OPTIONS, a.pagefile_percent);
        set_check(self.chk_working_set, a.working_set_percent_enabled);
        set_combo_by_value(
            self.cmb_working_set,
            &PERCENT_OPTIONS,
            a.working_set_percent,
        );
        set_check(self.chk_interval, a.interval_enabled);
        set_combo_by_value(self.cmb_interval, &INTERVAL_OPTIONS, a.interval_minutes);
        set_check(self.chk_cache_purge, a.cache_purge_enabled);
        set_combo_by_value(self.cmb_cache_min, &CACHE_MIN_OPTIONS, a.cache_min_mb);
        set_combo_by_value(self.cmb_free_max, &FREE_MAX_OPTIONS, a.free_max_mb);
        set_check(self.chk_fullscreen, a.skip_fullscreen);

        let t = &cfg.targets;
        set_check(self.chk_file_cache, t.file_cache);
        set_check(self.chk_ws_target, t.working_set);
        set_check(self.chk_standby_low, t.standby_low_priority);
        set_check(self.chk_registry, t.registry_cache);
        set_check(self.chk_combine, t.combine_memory);
        set_check(self.chk_standby_list, t.standby_list);
        set_check(self.chk_modified, t.modified_page_list);

        let g = &cfg.general;
        self.set_tray_click_action(g.tray_click_action);
        set_check(self.chk_autostart, g.run_at_startup);
        set_check(self.chk_auto_update, g.auto_check_updates);
        set_check(self.chk_hotkey, g.hotkey_enabled);
        self.set_theme_button_label(g.theme);

        let n = &cfg.night_color;
        set_check(self.chk_night_enabled, n.enabled);
        self.set_night_schedule_mode(n.schedule_mode);
        set_text(self.edt_night_lat, &format!("{:.4}", n.latitude));
        set_text(self.edt_night_lon, &format!("{:.4}", n.longitude));
        set_combo_by_value(self.cmb_night_kelvin, &NIGHT_KELVIN_OPTIONS, n.night_kelvin);
        set_combo_by_value(
            self.cmb_late_kelvin,
            &LATE_NIGHT_KELVIN_OPTIONS,
            n.late_night_kelvin,
        );
        set_combo_by_value(self.cmb_night_start, &NIGHT_HOUR_OPTIONS, n.start_minute);
        set_combo_by_value(self.cmb_night_end, &NIGHT_HOUR_OPTIONS, n.end_minute);
        set_combo_by_value(
            self.cmb_night_transition,
            &NIGHT_TRANSITION_OPTIONS,
            n.transition_minutes,
        );
        set_check(self.chk_night_fullscreen, n.pause_in_fullscreen);
        set_check(self.chk_night_pause_hotkey, n.pause_hotkey_enabled);
        self.set_night_pause_hotkey_text(&cfg.hotkeys.night_pause.label());

        let k = &cfg.keep_awake;
        set_check(self.chk_keep_awake, k.enabled);
        set_check(self.chk_keep_display, k.keep_display_on);
        set_check(self.chk_keep_battery, k.disable_on_battery);
        set_combo_by_value(
            self.cmb_keep_duration,
            &KEEP_AWAKE_DURATION_OPTIONS,
            k.duration_minutes,
        );

        let cp = &cfg.clipboard;
        set_check(self.chk_clipboard, cp.enabled);
        set_check(self.chk_clipboard_hotkey, cp.open_hotkey_enabled);
        set_combo_by_value(
            self.cmb_clipboard_retention,
            &CLIPBOARD_RETENTION_OPTIONS,
            cp.retention_days,
        );
        set_combo_by_value(
            self.cmb_clipboard_max,
            &CLIPBOARD_MAX_ITEMS_OPTIONS,
            cp.max_items,
        );
        self.set_clipboard_note(&cfg.hotkeys.clipboard.label());
    }

    pub fn apply_enabled(&self, cfg: &Config, cleaning: bool) {
        let a = &cfg.auto_clean;
        enable_window(self.cmb_physical, a.physical_percent_enabled);
        enable_window(self.cmb_pagefile, a.pagefile_percent_enabled);
        enable_window(self.cmb_working_set, a.working_set_percent_enabled);
        enable_window(self.cmb_interval, a.interval_enabled);
        enable_window(self.cmb_cache_min, a.cache_purge_enabled);
        enable_window(self.cmb_free_max, a.cache_purge_enabled);
        let night = cfg.night_color.enabled;
        let sunset = cfg.night_color.schedule_mode == NightScheduleMode::SunsetSunrise;
        enable_window(self.cmb_night_mode, night);
        enable_window(self.cmb_night_kelvin, night);
        enable_window(self.cmb_late_kelvin, night);
        enable_window(self.cmb_night_transition, night);
        enable_window(self.cmb_night_start, night && !sunset);
        enable_window(self.cmb_night_end, night && !sunset);
        enable_window(self.edt_night_lat, night && sunset);
        enable_window(self.edt_night_lon, night && sunset);
        enable_window(self.chk_night_fullscreen, night);
        enable_window(self.chk_night_pause_hotkey, night);
        let awake = cfg.keep_awake.enabled;
        enable_window(self.chk_keep_display, awake);
        enable_window(self.cmb_keep_duration, awake);
        enable_window(self.chk_keep_battery, awake);
        let clip = cfg.clipboard.enabled;
        enable_window(self.chk_clipboard_pause, clip);
        enable_window(self.cmb_clipboard_retention, clip);
        enable_window(self.cmb_clipboard_max, clip);
        enable_window(
            self.advanced.get(advanced::RUN),
            !cleaning && cfg.targets.any_enabled(),
        );
        enable_window(self.btn_clean, !cleaning && cfg.targets.any_enabled());
    }

    pub fn update_metrics(&self, m: &Metrics) {
        self.advanced.metrics.set(*m);
        unsafe {
            let _ = InvalidateRect(Some(self.advanced.get(advanced::CARDS)), None, false);
        }
        let pct = m.phys_pct();
        set_text(
            self.advanced.get(advanced::USAGE),
            &format!(
                "RAM {:.0}%\r\n{} 가용",
                pct,
                crate::util::format_freed(m.avail_phys)
            ),
        );
        set_text(
            self.home_heading,
            &format!(
                "메모리   {} / {}",
                crate::util::format_freed(m.used_phys()),
                crate::util::format_freed(m.total_phys)
            ),
        );

        if !self.meter.0.is_null() {
            unsafe {
                let _ = InvalidateRect(Some(self.meter), None, false);
            }
        }
    }

    pub fn invalidate_trend(&self) {
        if self.trend.0.is_null() {
            return;
        }
        unsafe {
            let _ = InvalidateRect(Some(self.trend), None, false);
        }
    }

    pub fn update_cleaning(&self, cleaning: bool) {
        set_text(
            self.btn_clean,
            if cleaning {
                "정리 중..."
            } else {
                "정리하기"
            },
        );
    }

    pub fn refresh_history(&self, history: &CleanHistory) {
        self.advanced.stats(history);
        let effect = history
            .records
            .first()
            .and_then(|r| r.delta_30s)
            .map(|n| {
                format!(
                    "30초 후 가용량  {}{}",
                    if n >= 0 { "+" } else { "−" },
                    crate::util::format_freed(n.unsigned_abs())
                )
            })
            .unwrap_or_else(|| "30초 후 가용량   —".to_string());
        set_text(self.advanced.get(advanced::EFFECT), &effect);
        set_text(self.history_summary, &history::summary_text(history));
        if self.history_list.0.is_null() {
            return;
        }
        unsafe {
            SendMessageW(self.history_list, LVM_DELETEALLITEMS, None, None);
            for (row, record) in history.records.iter().enumerate() {
                let cells = history::row_cells(record);
                let mut first = wide(&cells[0]);
                let item = LVITEMW {
                    mask: LVIF_TEXT,
                    iItem: row as i32,
                    iSubItem: 0,
                    pszText: PWSTR(first.as_mut_ptr()),
                    cchTextMax: first.len() as i32,
                    ..Default::default()
                };
                SendMessageW(
                    self.history_list,
                    LVM_INSERTITEMW,
                    None,
                    Some(LPARAM(&item as *const LVITEMW as isize)),
                );
                for (sub, cell) in cells.iter().enumerate().skip(1) {
                    let mut text = wide(cell);
                    let sub_item = LVITEMW {
                        iItem: row as i32,
                        iSubItem: sub as i32,
                        pszText: PWSTR(text.as_mut_ptr()),
                        cchTextMax: text.len() as i32,
                        ..Default::default()
                    };
                    SendMessageW(
                        self.history_list,
                        LVM_SETITEMTEXTW,
                        Some(WPARAM(row)),
                        Some(LPARAM(&sub_item as *const LVITEMW as isize)),
                    );
                }
            }
        }
    }

    pub fn animate(&mut self) -> bool {
        let Some((start, bytes, final_label)) = &self.animation else {
            return false;
        };
        let t = (start.elapsed().as_secs_f64() / 0.85).min(1.);
        if t >= 1. {
            self.set_last_report(final_label);
            self.animation = None;
        } else {
            self.set_last_report(&format!(
                "정리 완료   +{}",
                crate::util::format_freed((*bytes as f64 * (1. - (1. - t).powi(3))) as u64)
            ));
        }
        unsafe {
            let _ = InvalidateRect(Some(self.btn_clean), None, false);
        }
        self.animation.is_some()
    }
    pub fn set_last_report(&self, text: &str) {
        set_text(self.last_report, text);
    }

    pub fn set_tray_hint(&self, action: TrayClickAction) {
        set_text(self.tray_hint, tray_hint_text(action));
    }

    pub fn set_tray_click_action(&self, action: TrayClickAction) {
        let index = match action {
            TrayClickAction::Clean => 0,
            TrayClickAction::OpenWindow => 1,
            TrayClickAction::Nothing => 2,
        };
        unsafe {
            SendMessageW(self.cmb_tray_click, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
    }

    pub fn selected_tray_click_action(&self) -> Option<TrayClickAction> {
        let index = unsafe { SendMessageW(self.cmb_tray_click, CB_GETCURSEL, None, None).0 };
        match index {
            0 => Some(TrayClickAction::Clean),
            1 => Some(TrayClickAction::OpenWindow),
            2 => Some(TrayClickAction::Nothing),
            _ => None,
        }
    }

    pub fn set_history_clear_enabled(&self, enabled: bool) {
        enable_window(self.btn_history_clear, enabled);
    }

    pub fn set_auto_paused(&self, paused: bool) {
        set_text(
            self.pause_label,
            if paused {
                "자동 정리 일시 중지됨"
            } else {
                ""
            },
        );
    }

    pub fn update_update_state(&self, state: &UpdateState) {
        let (caption, enabled) = state.primary_button();
        set_text(self.btn_update, &caption);
        enable_window(self.btn_update, enabled);
        set_text(self.lbl_update_status, &state.status_text());
    }

    pub fn selected_physical_percent(&self) -> Option<u32> {
        combo_selected_value(self.cmb_physical, &PERCENT_OPTIONS)
    }

    pub fn selected_pagefile_percent(&self) -> Option<u32> {
        combo_selected_value(self.cmb_pagefile, &PERCENT_OPTIONS)
    }

    pub fn selected_working_set_percent(&self) -> Option<u32> {
        combo_selected_value(self.cmb_working_set, &PERCENT_OPTIONS)
    }

    pub fn selected_interval_minutes(&self) -> Option<u32> {
        combo_selected_value(self.cmb_interval, &INTERVAL_OPTIONS)
    }

    pub fn selected_cache_min_mb(&self) -> Option<u32> {
        combo_selected_value(self.cmb_cache_min, &CACHE_MIN_OPTIONS)
    }

    pub fn selected_free_max_mb(&self) -> Option<u32> {
        combo_selected_value(self.cmb_free_max, &FREE_MAX_OPTIONS)
    }

    pub fn selected_night_kelvin(&self) -> Option<u32> {
        combo_selected_value(self.cmb_night_kelvin, &NIGHT_KELVIN_OPTIONS)
    }

    pub fn selected_late_night_kelvin(&self) -> Option<u32> {
        combo_selected_value(self.cmb_late_kelvin, &LATE_NIGHT_KELVIN_OPTIONS)
    }

    pub fn selected_night_start_minute(&self) -> Option<u32> {
        combo_selected_value(self.cmb_night_start, &NIGHT_HOUR_OPTIONS)
    }

    pub fn selected_night_end_minute(&self) -> Option<u32> {
        combo_selected_value(self.cmb_night_end, &NIGHT_HOUR_OPTIONS)
    }

    pub fn selected_night_transition_minutes(&self) -> Option<u32> {
        combo_selected_value(self.cmb_night_transition, &NIGHT_TRANSITION_OPTIONS)
    }

    pub fn set_night_schedule_mode(&self, mode: NightScheduleMode) {
        if self.cmb_night_mode.0.is_null() {
            return;
        }
        let index = match mode {
            NightScheduleMode::Fixed => 0,
            NightScheduleMode::SunsetSunrise => 1,
        };
        unsafe {
            SendMessageW(self.cmb_night_mode, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
    }

    pub fn selected_night_schedule_mode(&self) -> Option<NightScheduleMode> {
        if self.cmb_night_mode.0.is_null() {
            return None;
        }
        let index = unsafe { SendMessageW(self.cmb_night_mode, CB_GETCURSEL, None, None).0 };
        match index {
            0 => Some(NightScheduleMode::Fixed),
            1 => Some(NightScheduleMode::SunsetSunrise),
            _ => None,
        }
    }

    pub fn night_latitude(&self) -> Option<f64> {
        parse_latitude(&get_text(self.edt_night_lat))
    }

    pub fn night_longitude(&self) -> Option<f64> {
        parse_longitude(&get_text(self.edt_night_lon))
    }

    pub fn selected_keep_awake_duration(&self) -> Option<u32> {
        combo_selected_value(self.cmb_keep_duration, &KEEP_AWAKE_DURATION_OPTIONS)
    }

    pub fn set_keep_awake_status(&self, enabled: bool, remaining_secs: Option<u64>) {
        let text = if !enabled {
            "현재: 꺼짐".to_string()
        } else if let Some(secs) = remaining_secs {
            format!(
                "현재: 켜짐 · 남은 시간 {}",
                crate::keep_awake::format_remaining(secs)
            )
        } else {
            "현재: 켜짐 (무기한)".to_string()
        };
        set_text(self.lbl_keep_status, &text);
    }

    pub fn selected_clipboard_retention(&self) -> Option<u32> {
        combo_selected_value(self.cmb_clipboard_retention, &CLIPBOARD_RETENTION_OPTIONS)
    }

    pub fn selected_clipboard_max_items(&self) -> Option<u32> {
        combo_selected_value(self.cmb_clipboard_max, &CLIPBOARD_MAX_ITEMS_OPTIONS)
    }

    pub fn set_clipboard_status(&self, enabled: bool, paused: bool, count: usize) {
        let text = if !enabled {
            format!("현재: 꺼짐 · 기록 {}개", format_int(count as u64))
        } else if paused {
            format!("현재: 일시 정지됨 · 기록 {}개", format_int(count as u64))
        } else {
            format!("현재: 기록 중 · {}개", format_int(count as u64))
        };
        set_text(self.lbl_clipboard_status, &text);
    }

    pub fn set_clipboard_note(&self, chord_label: &str) {
        set_text(self.lbl_clipboard_note, &clipboard_note_text(chord_label));
    }

    pub fn set_night_pause_hotkey_text(&self, chord_label: &str) {
        set_text(
            self.chk_night_pause_hotkey,
            &night_pause_hotkey_text(chord_label),
        );
    }

    pub fn set_theme_button_label(&self, mode: ThemeMode) {
        let label = match mode {
            ThemeMode::System => "테마: 시스템",
            ThemeMode::Light => "테마: 라이트",
            ThemeMode::Dark => "테마: 다크",
        };
        set_text(self.btn_theme, label);
    }

    /// Recreate brushes, re-theme child controls and repaint the main window.
    pub fn set_theme(&mut self, dark: bool) {
        theme::replace_brush(&mut self.bg_brush);
        theme::apply_window_theme(self.hwnd, dark);
        theme::apply_listview_theme(self.history_list);
        unsafe {
            let _ = InvalidateRect(Some(self.meter), None, false);
            let _ = InvalidateRect(Some(self.trend), None, false);
        }
    }

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        self.advanced.show(page);
        for n in [
            self.nav_home,
            self.nav_smart,
            self.nav_history,
            self.nav_night,
            self.nav_tools,
            self.nav_settings,
        ] {
            show_control(n, page != Page::Widget);
        }
        unsafe {
            let _ = InvalidateRect(Some(self.nav_smart), None, true);
        }
        let show_home = page == Page::Home;
        let show_history = page == Page::History;
        let show_night = page == Page::Night;
        let show_tools = page == Page::Tools;
        let show_settings = page == Page::Settings;
        let home = [
            self.meter,
            self.trend,
            self.home_heading,
            self.admin_label,
            self.btn_clean,
            self.last_report,
            self.tray_hint,
            self.pause_label,
        ];
        let history_controls = [
            self.history_summary,
            self.history_list,
            self.btn_history_clear,
        ];
        let night_controls = [
            self.night_heading,
            self.grp_night,
            self.chk_night_enabled,
            self.lbl_night_mode,
            self.cmb_night_mode,
            self.lbl_night_kelvin,
            self.cmb_night_kelvin,
            self.lbl_late_kelvin,
            self.cmb_late_kelvin,
            self.lbl_night_start,
            self.cmb_night_start,
            self.lbl_night_end,
            self.cmb_night_end,
            self.lbl_night_transition,
            self.cmb_night_transition,
            self.lbl_night_lat,
            self.edt_night_lat,
            self.lbl_night_lon,
            self.edt_night_lon,
            self.lbl_night_note,
            self.lbl_night_note2,
            self.lbl_night_note3,
            self.grp_night_pause,
            self.chk_night_fullscreen,
            self.chk_night_pause_hotkey,
        ];
        let tools_controls = [
            self.tools_heading,
            self.grp_keep_awake,
            self.chk_keep_awake,
            self.chk_keep_display,
            self.lbl_keep_duration,
            self.cmb_keep_duration,
            self.chk_keep_battery,
            self.lbl_keep_note,
            self.lbl_keep_status,
            self.grp_clipboard,
            self.chk_clipboard,
            self.btn_clipboard_open,
            self.btn_clipboard_protect,
            self.chk_clipboard_pause,
            self.chk_clipboard_hotkey,
            self.lbl_clipboard_retention,
            self.cmb_clipboard_retention,
            self.lbl_clipboard_max,
            self.cmb_clipboard_max,
            self.lbl_clipboard_note,
            self.lbl_clipboard_status,
        ];
        let settings = [
            self.grp_auto,
            self.grp_targets,
            self.grp_general,
            self.chk_physical,
            self.cmb_physical,
            self.lbl_physical_suffix,
            self.chk_pagefile,
            self.cmb_pagefile,
            self.lbl_pagefile_suffix,
            self.chk_working_set,
            self.cmb_working_set,
            self.lbl_working_set_suffix,
            self.chk_interval,
            self.cmb_interval,
            self.lbl_interval_suffix,
            self.chk_cache_purge,
            self.lbl_cache_prefix,
            self.cmb_cache_min,
            self.lbl_cache_mid,
            self.cmb_free_max,
            self.chk_fullscreen,
            self.chk_file_cache,
            self.chk_ws_target,
            self.chk_standby_low,
            self.chk_registry,
            self.chk_combine,
            self.chk_standby_list,
            self.chk_modified,
            self.lbl_targets_note,
            self.lbl_tray_click,
            self.cmb_tray_click,
            self.chk_autostart,
            self.chk_auto_update,
            self.chk_hotkey,
            self.btn_hotkeys,
            self.btn_theme,
            self.lbl_version,
            self.btn_update,
            self.btn_defaults,
            self.lbl_update_status,
        ];

        for hwnd in home {
            show_control(hwnd, show_home);
        }
        for hwnd in history_controls {
            show_control(hwnd, show_history);
        }
        for hwnd in night_controls {
            show_control(hwnd, show_night);
        }
        for hwnd in tools_controls {
            show_control(hwnd, show_tools);
        }
        for hwnd in settings {
            show_control(hwnd, show_settings);
        }
        unsafe {
            let _ = InvalidateRect(Some(self.nav_home), None, true);
            let _ = InvalidateRect(Some(self.nav_history), None, true);
            let _ = InvalidateRect(Some(self.nav_night), None, true);
            let _ = InvalidateRect(Some(self.nav_tools), None, true);
            let _ = InvalidateRect(Some(self.nav_settings), None, true);
        }
    }
}

pub fn layout(ui: &mut Ui, dpi: u32) {
    let dpi = if dpi < 48 { 96 } else { dpi };
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(ui.hwnd, &mut rc);
    }
    let size = Grid::new(rc, dpi);
    let font_dpi = if ui.page == Page::Widget {
        dpi
    } else {
        size.font_dpi(dpi)
    };
    ui.dpi = dpi;
    if ui.font_dpi != font_dpi {
        ui.font_dpi = font_dpi;
        let old = std::mem::replace(&mut ui.fonts, Fonts::create(font_dpi));
        ui.dpi = dpi;
        ui.apply_fonts();
        old.delete();
    }
    ui.advanced.layout(size, dpi);
    if ui.page == Page::Widget {
        return;
    }
    let place_rect = |w, x, y, width, height, _dpi: u32| size.place(w, [x, y, width, height]);
    let move_control = place_rect;
    let combo_h = 200;
    for (i, w) in [
        ui.nav_home,
        ui.nav_smart,
        ui.nav_history,
        ui.nav_night,
        ui.nav_tools,
        ui.nav_settings,
    ]
    .into_iter()
    .enumerate()
    {
        place_rect(w, 10 + i as i32 * 64, 4, 60, 24, dpi);
    }

    // Home page.
    place_rect(ui.home_heading, 20, 34, 266, 20, dpi);
    place_rect(ui.admin_label, 290, 37, 90, 16, dpi);
    place_rect(ui.meter, 20, 54, 360, 76, dpi);
    place_rect(ui.trend, 20, 132, 360, 86, dpi);
    place_rect(ui.btn_clean, 20, 306, 214, 34, dpi);
    place_rect(ui.last_report, 20, 344, 360, 18, dpi);
    place_rect(ui.tray_hint, 20, 386, 360, 16, dpi);

    place_rect(ui.pause_label, 20, 411, 360, 16, dpi);

    // History page.
    place_rect(ui.history_summary, 20, 34, 360, 18, dpi);
    place_rect(ui.history_list, 20, 54, 360, 350, dpi);
    place_rect(ui.btn_history_clear, 20, 410, 110, 24, dpi);
    if !ui.history_list.0.is_null() {
        for (index, width) in history_column_widths(size.w * 96 / 400)
            .into_iter()
            .enumerate()
        {
            unsafe {
                SendMessageW(
                    ui.history_list,
                    LVM_SETCOLUMNWIDTH,
                    Some(WPARAM(index)),
                    Some(LPARAM(width as isize)),
                );
            }
        }
    }

    // Night color page.
    place_rect(ui.night_heading, 16, 34, 230, 20, dpi);
    place_rect(ui.grp_night, 12, 58, 376, 312, dpi);
    place_rect(ui.chk_night_enabled, 24, 76, 352, 18, dpi);
    place_rect(ui.lbl_night_mode, 24, 102, 64, 16, dpi);
    move_control(ui.cmb_night_mode, 94, 99, 140, combo_h, dpi);
    place_rect(ui.lbl_night_kelvin, 24, 126, 64, 16, dpi);
    move_control(ui.cmb_night_kelvin, 94, 123, 110, combo_h, dpi);
    place_rect(ui.lbl_late_kelvin, 24, 150, 64, 16, dpi);
    move_control(ui.cmb_late_kelvin, 94, 147, 110, combo_h, dpi);
    place_rect(ui.lbl_night_start, 24, 174, 48, 16, dpi);
    move_control(ui.cmb_night_start, 74, 171, 80, combo_h, dpi);
    place_rect(ui.lbl_night_end, 176, 174, 48, 16, dpi);
    move_control(ui.cmb_night_end, 226, 171, 80, combo_h, dpi);
    place_rect(ui.lbl_night_transition, 24, 198, 64, 16, dpi);
    move_control(ui.cmb_night_transition, 94, 195, 100, combo_h, dpi);
    place_rect(ui.lbl_night_lat, 24, 222, 28, 16, dpi);
    place_rect(ui.edt_night_lat, 58, 219, 80, 20, dpi);
    place_rect(ui.lbl_night_lon, 160, 222, 28, 16, dpi);
    place_rect(ui.edt_night_lon, 194, 219, 100, 20, dpi);
    place_rect(ui.lbl_night_note, 24, 246, 352, 54, dpi);
    place_rect(ui.lbl_night_note2, 24, 302, 352, 28, dpi);
    place_rect(ui.lbl_night_note3, 24, 332, 352, 28, dpi);
    place_rect(ui.grp_night_pause, 12, 376, 376, 66, dpi);
    place_rect(ui.chk_night_fullscreen, 24, 396, 352, 18, dpi);
    place_rect(ui.chk_night_pause_hotkey, 24, 420, 352, 18, dpi);

    // Tools page.
    place_rect(ui.tools_heading, 16, 34, 368, 20, dpi);
    place_rect(ui.grp_keep_awake, 12, 58, 376, 164, dpi);
    place_rect(ui.chk_keep_awake, 24, 74, 352, 18, dpi);
    place_rect(ui.chk_keep_display, 24, 96, 352, 18, dpi);
    place_rect(ui.lbl_keep_duration, 24, 120, 64, 16, dpi);
    move_control(ui.cmb_keep_duration, 94, 117, 110, combo_h, dpi);
    place_rect(ui.chk_keep_battery, 24, 140, 352, 18, dpi);
    place_rect(ui.lbl_keep_note, 24, 162, 352, 28, dpi);
    place_rect(ui.lbl_keep_status, 24, 194, 352, 18, dpi);

    place_rect(ui.grp_clipboard, 12, 228, 376, 214, dpi);
    place_rect(ui.chk_clipboard, 24, 246, 352, 18, dpi);
    place_rect(ui.btn_clipboard_open, 24, 268, 110, 26, dpi);
    place_rect(ui.chk_clipboard_pause, 144, 272, 92, 18, dpi);
    place_rect(ui.chk_clipboard_hotkey, 242, 272, 142, 18, dpi);
    place_rect(ui.lbl_clipboard_retention, 24, 306, 64, 16, dpi);
    move_control(ui.cmb_clipboard_retention, 94, 303, 96, combo_h, dpi);
    place_rect(ui.lbl_clipboard_max, 206, 306, 64, 16, dpi);
    move_control(ui.cmb_clipboard_max, 276, 303, 102, combo_h, dpi);
    place_rect(ui.btn_clipboard_protect, 24, 330, 110, 24, dpi);
    place_rect(ui.lbl_clipboard_note, 24, 356, 352, 56, dpi);
    place_rect(ui.lbl_clipboard_status, 24, 416, 352, 18, dpi);

    // Settings page: three group boxes.
    place_rect(ui.grp_auto, 12, 32, 376, 134, dpi);
    place_rect(ui.grp_targets, 12, 170, 376, 114, dpi);
    place_rect(ui.grp_general, 12, 288, 376, 144, dpi);

    let auto_rows = [50, 69, 88, 107, 126, 145];
    for (chk, cmb, lbl, y) in [
        (
            ui.chk_physical,
            ui.cmb_physical,
            ui.lbl_physical_suffix,
            auto_rows[0],
        ),
        (
            ui.chk_pagefile,
            ui.cmb_pagefile,
            ui.lbl_pagefile_suffix,
            auto_rows[1],
        ),
        (
            ui.chk_working_set,
            ui.cmb_working_set,
            ui.lbl_working_set_suffix,
            auto_rows[2],
        ),
        (
            ui.chk_interval,
            ui.cmb_interval,
            ui.lbl_interval_suffix,
            auto_rows[3],
        ),
    ] {
        place_rect(chk, 24, y, 100, 18, dpi);
        move_control(cmb, 126, y - 2, 64, combo_h, dpi);
        place_rect(lbl, 194, y + 1, 170, 16, dpi);
    }
    let cache_y = auto_rows[4];
    place_rect(ui.chk_cache_purge, 24, cache_y, 110, 18, dpi);
    place_rect(ui.lbl_cache_prefix, 134, cache_y + 1, 36, 16, dpi);
    move_control(ui.cmb_cache_min, 170, cache_y - 2, 74, combo_h, dpi);
    place_rect(ui.lbl_cache_mid, 246, cache_y + 1, 34, 16, dpi);
    move_control(ui.cmb_free_max, 282, cache_y - 2, 78, combo_h, dpi);
    place_rect(ui.chk_fullscreen, 24, auto_rows[5], 352, 18, dpi);

    // Group 2 (targets): two columns.
    let target_rows = [188, 207, 226, 245];
    let left = [
        ui.chk_file_cache,
        ui.chk_ws_target,
        ui.chk_standby_low,
        ui.chk_registry,
    ];
    let right = [ui.chk_combine, ui.chk_standby_list, ui.chk_modified];
    for (i, y) in target_rows.into_iter().enumerate() {
        place_rect(left[i], 24, y, 164, 18, dpi);
        if let Some(&hwnd) = right.get(i) {
            place_rect(hwnd, 194, y, 170, 18, dpi);
        }
    }
    place_rect(ui.lbl_targets_note, 24, 266, 352, 14, dpi);

    // Group 3 (general).
    place_rect(ui.lbl_tray_click, 24, 304, 112, 16, dpi);
    move_control(ui.cmb_tray_click, 140, 301, 130, combo_h, dpi);
    place_rect(ui.btn_theme, 276, 301, 100, 24, dpi);
    place_rect(ui.chk_autostart, 24, 323, 352, 18, dpi);
    place_rect(ui.chk_auto_update, 24, 342, 352, 18, dpi);
    place_rect(ui.chk_hotkey, 24, 361, 190, 18, dpi);
    place_rect(ui.btn_hotkeys, 218, 357, 100, 24, dpi);
    place_rect(ui.lbl_version, 24, 385, 100, 16, dpi);
    place_rect(ui.btn_defaults, 150, 381, 80, 24, dpi);
    place_rect(ui.btn_update, 238, 381, 124, 24, dpi);
    place_rect(ui.lbl_update_status, 24, 409, 222, 16, dpi);

    unsafe {
        let _ = InvalidateRect(Some(ui.meter), None, false);
        let _ = InvalidateRect(Some(ui.trend), None, false);
    }
}

fn night_pause_hotkey_text(chord_label: &str) -> String {
    format!("전역 단축키로 야간 색온도 일시 중지 ({chord_label})")
}

fn clipboard_note_text(chord_label: &str) -> String {
    format!(
        "텍스트·링크(URL)·파일·이미지를 자동 기록합니다. 비밀번호 관리자·카드/주민번호는 저장하지 않습니다.\n기록 창에서 Enter로 바로 붙여넣기, Ctrl+1~9로 빠른 붙여넣기. 전역 단축키는 {chord_label}입니다."
    )
}

pub fn get_dpi(hwnd: HWND) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi < 48 { 96 } else { dpi }
}

#[derive(Clone, Copy)]
pub(super) struct Grid {
    w: u32,
    h: u32,
}
impl Grid {
    fn new(rc: RECT, dpi: u32) -> Self {
        Self {
            w: rc.right.max(scale_logical(400, dpi)) as u32,
            h: rc.bottom.max(scale_logical(448, dpi)) as u32,
        }
    }
    fn font_dpi(self, dpi: u32) -> u32 {
        (self.w * 96 / 400).min(self.h * 96 / 448).min(dpi * 5 / 4)
    }
    fn place(self, w: HWND, [x, y, width, height]: [i32; 4]) {
        let sx = |x| (x * self.w as i32 + 200) / 400i32;
        let sy = |y| (y * self.h as i32 + 224) / 448i32;
        unsafe {
            let _ = MoveWindow(
                w,
                sx(x),
                sy(y),
                sx(x + width) - sx(x),
                sy(y + height) - sy(y),
                true,
            );
        }
    }
}
pub fn window_size(dpi: u32, compact: bool, widget: bool) -> (i32, i32) {
    let (width, height) = if widget {
        (264, 66)
    } else if compact {
        (LOGICAL_WIDTH, LOGICAL_HEIGHT)
    } else {
        (480, 560)
    };
    let style = main_window_style();
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: scale_logical(width, dpi),
        bottom: scale_logical(height, dpi),
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE(0), dpi);
    }
    (rc.right - rc.left, rc.bottom - rc.top)
}
pub fn resize_main_window(hwnd: HWND, dpi: u32, compact: bool, widget: bool) {
    let (w, h) = window_size(dpi, compact, widget);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn draw_button(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    unsafe {
        let hdc = dis.hDC;
        let id = dis.CtlID as usize;
        if visual::draw(ui, dis) {
            return;
        }
        let selected = match id {
            advanced::SMART => ui.page == Page::Smart,
            ID_NAV_HOME => ui.page == Page::Home,
            ID_NAV_HISTORY => matches!(ui.page, Page::History | Page::Stats),
            ID_NAV_NIGHT => matches!(ui.page, Page::Night | Page::Displays),
            ID_NAV_TOOLS => ui.page == Page::Tools,
            _ => matches!(ui.page, Page::Settings | Page::Search),
        };
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let bg = if selected {
            theme::accent_soft()
        } else if pressed {
            theme::pressed()
        } else {
            theme::bg()
        };
        visual::block(hdc, dis.rcItem, theme::bg(), 1);
        visual::block(hdc, dis.rcItem, bg, scale_logical(12, ui.dpi));

        if selected {
            let line = RECT {
                left: dis.rcItem.left + 8,
                top: dis.rcItem.bottom - 3,
                right: dis.rcItem.right - 8,
                bottom: dis.rcItem.bottom - 1,
            };
            let accent = CreateSolidBrush(theme::accent());
            FillRect(hdc, &line, accent);
            let _ = DeleteObject(HGDIOBJ(accent.0));
        }

        let old_font = SelectObject(hdc, HGDIOBJ(ui.fonts.nav.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(
            hdc,
            if selected {
                theme::accent()
            } else {
                theme::muted()
            },
        );
        let title = match id {
            advanced::SMART => "스마트",
            ID_NAV_HOME => "홈",
            ID_NAV_HISTORY => "기록",
            ID_NAV_NIGHT => "야간",
            ID_NAV_TOOLS => "도구",
            _ => "설정",
        };
        let mut text: Vec<u16> = title.encode_utf16().collect();
        let mut rc = dis.rcItem;
        DrawTextW(
            hdc,
            &mut text,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(hdc, old_font);
    }
}
