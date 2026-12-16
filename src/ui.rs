//! Win32 UI: controls, layout, metrics formatting and GDI drawing.

use crate::app::App;
use crate::cleaner::CleanReport;
use crate::config::{
    CACHE_MIN_OPTIONS, Config, FREE_MAX_OPTIONS, INTERVAL_OPTIONS, PERCENT_OPTIONS,
};
use crate::history::{self, CleanHistory};
use crate::memory::Metrics;
use crate::updater::{UpdateState, current_version};
use crate::util::{MIB, format_freed_phrase, format_mb, format_percent, wide};
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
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
    GW_CHILD, GW_HWNDNEXT, GWL_STYLE, GWLP_USERDATA, GetClientRect, GetParent, GetWindow,
    GetWindowLongPtrW, HMENU, IDC_ARROW, IsWindowVisible, LoadCursorW, MoveWindow,
    RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW,
    SetWindowPos, SetWindowTextW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ERASEBKGND,
    WM_PAINT, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_MINIMIZEBOX,
    WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{PCWSTR, PWSTR, w};

const LOGICAL_WIDTH: i32 = 480;
const LOGICAL_HEIGHT: i32 = 600;

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    COLORREF(r | (g << 8) | (b << 16))
}

pub const COLOR_BG: COLORREF = rgb(255, 255, 255);
pub const COLOR_TEXT: COLORREF = rgb(32, 32, 32);
const COLOR_MUTED: COLORREF = rgb(112, 112, 112);
const COLOR_ACCENT: COLORREF = rgb(30, 120, 210);
const COLOR_ACCENT_SOFT: COLORREF = rgb(227, 240, 253);
const COLOR_PRESSED: COLORREF = rgb(238, 242, 247);
const COLOR_TRACK: COLORREF = rgb(230, 234, 240);
const COLOR_ORANGE: COLORREF = rgb(242, 153, 74);
const COLOR_RED: COLORREF = rgb(235, 87, 87);

pub const ID_NAV_HOME: usize = 100;
pub const ID_NAV_SETTINGS: usize = 101;
const ID_METER: usize = 102;
pub const ID_BTN_CLEAN: usize = 103;
pub const ID_NAV_HISTORY: usize = 104;
const ID_HISTORY_LIST: usize = 105;
pub const ID_BTN_HISTORY_CLEAR: usize = 106;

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

pub const ID_CHK_TRAY_CLICK: usize = 400;
pub const ID_CHK_AUTOSTART: usize = 401;
pub const ID_CHK_AUTO_UPDATE: usize = 402;
pub const ID_BTN_UPDATE: usize = 403;
pub const ID_BTN_DEFAULTS: usize = 404;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    History,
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
            title: make_font(17, FW_BOLD.0 as i32, dpi),
            group: make_font(14, FW_SEMIBOLD.0 as i32, dpi),
            body: make_font(13, FW_NORMAL.0 as i32, dpi),
            small: make_font(11, FW_NORMAL.0 as i32, dpi),
            button: make_font(16, FW_BOLD.0 as i32, dpi),
            big: make_font(46, FW_BOLD.0 as i32, dpi),
            nav: make_font(14, FW_BOLD.0 as i32, dpi),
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
    pub dpi: u32,
    pub fonts: Fonts,
    pub bg_brush: HBRUSH,
    pub page: Page,

    pub nav_home: HWND,
    pub nav_history: HWND,
    pub nav_settings: HWND,

    history_summary: HWND,
    history_list: HWND,
    btn_history_clear: HWND,

    meter: HWND,
    home_heading: HWND,
    admin_label: HWND,
    metric_names: [HWND; 4],
    metric_values: [HWND; 4],
    btn_clean: HWND,
    last_report: HWND,
    tray_hint: HWND,
    footer_hint: HWND,
    pause_label: HWND,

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

    pub chk_tray_click: HWND,
    pub chk_autostart: HWND,
    pub chk_auto_update: HWND,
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

pub fn scale_logical(v: i32, dpi: u32) -> i32 {
    (v as f64 * dpi as f64 / 96.0).round() as i32
}

pub fn metric_value_texts(m: &Metrics) -> [String; 4] {
    [
        format!(
            "{} / {} ({} 사용 중)",
            format_mb(m.used_phys() / MIB),
            format_mb(m.total_phys / MIB),
            format_percent(m.phys_pct())
        ),
        format!(
            "{} / {} ({} 사용 중)",
            format_mb(m.commit_used / MIB),
            format_mb(m.commit_total / MIB),
            format_percent(m.commit_pct())
        ),
        format!(
            "{} ({} 사용 중)",
            format_mb(m.ws_total / MIB),
            format_percent(m.ws_pct())
        ),
        format!(
            "{} ({} 사용 중)",
            format_mb(m.cached_bytes / MIB),
            format_percent(m.cached_pct())
        ),
    ]
}

pub fn format_last_report(manual: bool, time: &str, report: &CleanReport) -> String {
    let prefix = if manual {
        "마지막 정리"
    } else {
        "마지막 자동 정리"
    };
    if !report.any_success() {
        return format!("{prefix}: {time} · 정리 실패");
    }
    let freed = format_freed_phrase(report.freed_bytes);
    if report.any_failed() {
        format!("{prefix}: {time} · {freed} (일부 항목 실패)")
    } else {
        format!("{prefix}: {time} · {freed}")
    }
}

/// Completion balloon text for a manual clean, including failed targets.
pub fn manual_clean_balloon_text(report: &CleanReport) -> String {
    let mut text = format!(
        "메모리 정리 완료 · {}",
        format_freed_phrase(report.freed_bytes)
    );
    if report.any_failed() {
        text.push_str(&format!("\n일부 항목 실패: {}", report.failed.join(", ")));
    }
    text
}

pub fn tray_hint_text(clean_on_tray_click: bool) -> &'static str {
    if clean_on_tray_click {
        "트레이 아이콘을 클릭하면 바로 메모리를 정리합니다."
    } else {
        "트레이 아이콘을 클릭하면 이 창을 엽니다."
    }
}

/// ListView column widths (logical: 120/70/80/130 = 400) scaled for DPI.
pub fn history_column_widths(dpi: u32) -> [i32; 4] {
    [120, 70, 80, 130].map(|w| scale_logical(w, dpi))
}

pub fn main_window_style() -> WINDOW_STYLE {
    WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0)
}

fn current_hinstance() -> HINSTANCE {
    unsafe {
        GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    }
}

fn make_font(px: i32, weight: i32, dpi: u32) -> HFONT {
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

unsafe fn create_control(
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

fn make_label(parent: HWND, text: &str, flags: STATIC_STYLES, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE((SS_LEFT.0 | flags.0) | SS_NOPREFIX.0);
    unsafe { create_control(parent, w!("STATIC"), text, style, 0, hinst) }
}

fn make_checkbox(parent: HWND, text: &str, id: usize, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32);
    unsafe { create_control(parent, w!("BUTTON"), text, style, id, hinst) }
}

fn make_group(parent: HWND, text: &str, hinst: HINSTANCE) -> HWND {
    let style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_GROUPBOX as u32);
    unsafe { create_control(parent, w!("BUTTON"), text, style, 0, hinst) }
}

fn make_button(parent: HWND, text: &str, id: usize, hinst: HINSTANCE, owner_draw: bool) -> HWND {
    let kind = if owner_draw {
        BS_OWNERDRAW
    } else {
        BS_PUSHBUTTON
    };
    let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(kind as u32);
    unsafe { create_control(parent, w!("BUTTON"), text, style, id, hinst) }
}

fn make_combo(parent: HWND, id: usize, items: &[String], hinst: HINSTANCE) -> HWND {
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

pub fn register_classes(hinst: HINSTANCE) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(meter_wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("DalbearMeter"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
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
    let bg_brush = unsafe { CreateSolidBrush(COLOR_BG) };

    let percent_items: Vec<String> = PERCENT_OPTIONS.iter().map(|v| format!("{v}%")).collect();
    let interval_items: Vec<String> = INTERVAL_OPTIONS.iter().map(|v| format!("{v}분")).collect();
    let cache_min_items: Vec<String> = CACHE_MIN_OPTIONS
        .iter()
        .map(|v| format!("{v} MB"))
        .collect();
    let free_max_items: Vec<String> = FREE_MAX_OPTIONS.iter().map(|v| format!("{v} MB")).collect();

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

    let mut ui = Ui {
        dpi,
        fonts: Fonts::create(dpi),
        bg_brush,
        page: Page::Home,

        nav_home: make_button(parent, "홈", ID_NAV_HOME, hinst, true),
        nav_history: make_button(parent, "기록", ID_NAV_HISTORY, hinst, true),
        nav_settings: make_button(parent, "설정", ID_NAV_SETTINGS, hinst, true),

        history_summary: make_label(parent, "정리 기록이 아직 없습니다", SS_CENTER, hinst),
        history_list: create_history_list(parent, hinst, dpi),
        btn_history_clear: make_button(parent, "기록 지우기", ID_BTN_HISTORY_CLEAR, hinst, false),

        meter,
        home_heading: make_label(parent, "메모리 사용량", SS_LEFT, hinst),
        admin_label: make_label(parent, "관리자 권한으로 실행 중", SS_RIGHT, hinst),
        metric_names: [
            make_label(parent, "실제 메모리", SS_LEFT, hinst),
            make_label(parent, "가상 메모리", SS_LEFT, hinst),
            make_label(parent, "워킹 셋", SS_LEFT, hinst),
            make_label(parent, "캐시됨", SS_LEFT, hinst),
        ],
        metric_values: [
            make_label(parent, "-", SS_RIGHT, hinst),
            make_label(parent, "-", SS_RIGHT, hinst),
            make_label(parent, "-", SS_RIGHT, hinst),
            make_label(parent, "-", SS_RIGHT, hinst),
        ],
        btn_clean: make_button(parent, "정리하기", ID_BTN_CLEAN, hinst, false),
        last_report: make_label(parent, "아직 정리 기록이 없습니다", SS_CENTER, hinst),
        tray_hint: make_label(parent, tray_hint_text(true), SS_CENTER, hinst),
        footer_hint: make_label(
            parent,
            "메모리 사용량은 1초마다 갱신됩니다.",
            SS_CENTER,
            hinst,
        ),
        pause_label: make_label(parent, "", SS_CENTER, hinst),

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
            "* 표시 항목은 시스템 전체 캐시를 비워 일부 앱이 잠시 느려질 수 있습니다.",
            SS_LEFT,
            hinst,
        ),

        chk_tray_click: make_checkbox(
            parent,
            "트레이 아이콘 클릭 시 바로 정리",
            ID_CHK_TRAY_CLICK,
            hinst,
        ),
        chk_autostart: make_checkbox(parent, "Windows 시작 시 실행", ID_CHK_AUTOSTART, hinst),
        chk_auto_update: make_checkbox(parent, "업데이트 자동 확인", ID_CHK_AUTO_UPDATE, hinst),
        lbl_version: make_label(
            parent,
            &format!("버전 v{}", current_version()),
            SS_LEFT,
            hinst,
        ),
        btn_update: make_button(parent, "업데이트 확인", ID_BTN_UPDATE, hinst, false),
        btn_defaults: make_button(parent, "기본값으로", ID_BTN_DEFAULTS, hinst, false),
        lbl_update_status: make_label(parent, &UpdateState::Idle.status_text(), SS_LEFT, hinst),
    };

    ui.apply_fonts();
    ui.set_page(Page::Home);
    ui
}

impl Ui {
    fn apply_fonts(&self) {
        unsafe {
            set_font(self.nav_home, self.fonts.nav);
            set_font(self.nav_history, self.fonts.nav);
            set_font(self.nav_settings, self.fonts.nav);
            set_font(self.history_summary, self.fonts.body);
            set_font(self.history_list, self.fonts.body);
            set_font(self.btn_history_clear, self.fonts.body);
            set_font(self.home_heading, self.fonts.title);
            set_font(self.admin_label, self.fonts.small);
            for label in self.metric_names.iter().chain(self.metric_values.iter()) {
                set_font(*label, self.fonts.body);
            }
            set_font(self.btn_clean, self.fonts.button);
            set_font(self.last_report, self.fonts.body);
            set_font(self.tray_hint, self.fonts.small);
            set_font(self.footer_hint, self.fonts.small);
            set_font(self.pause_label, self.fonts.small);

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
                self.chk_tray_click,
                self.chk_autostart,
                self.chk_auto_update,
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
            ] {
                set_font(label, self.fonts.body);
            }
            set_font(self.lbl_targets_note, self.fonts.small);
            set_font(self.lbl_version, self.fonts.small);
            set_font(self.btn_update, self.fonts.body);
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
        set_check(self.chk_tray_click, g.clean_on_tray_click);
        set_check(self.chk_autostart, g.run_at_startup);
        set_check(self.chk_auto_update, g.auto_check_updates);
    }

    pub fn apply_enabled(&self, cfg: &Config, cleaning: bool) {
        let a = &cfg.auto_clean;
        enable_window(self.cmb_physical, a.physical_percent_enabled);
        enable_window(self.cmb_pagefile, a.pagefile_percent_enabled);
        enable_window(self.cmb_working_set, a.working_set_percent_enabled);
        enable_window(self.cmb_interval, a.interval_enabled);
        enable_window(self.cmb_cache_min, a.cache_purge_enabled);
        enable_window(self.cmb_free_max, a.cache_purge_enabled);
        enable_window(self.btn_clean, !cleaning && cfg.targets.any_enabled());
    }

    pub fn update_metrics(&self, m: &Metrics) {
        let texts = metric_value_texts(m);
        for (label, text) in self.metric_values.iter().zip(texts.iter()) {
            set_text(*label, text);
        }
        unsafe {
            let _ = InvalidateRect(Some(self.meter), None, false);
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

    pub fn set_last_report(&self, text: &str) {
        set_text(self.last_report, text);
    }

    pub fn set_tray_hint(&self, clean_on_tray_click: bool) {
        set_text(self.tray_hint, tray_hint_text(clean_on_tray_click));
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

    pub fn set_page(&mut self, page: Page) {
        self.page = page;
        let show_home = page == Page::Home;
        let show_history = page == Page::History;
        let show_settings = page == Page::Settings;
        let home = [
            self.meter,
            self.home_heading,
            self.admin_label,
            self.metric_names[0],
            self.metric_names[1],
            self.metric_names[2],
            self.metric_names[3],
            self.metric_values[0],
            self.metric_values[1],
            self.metric_values[2],
            self.metric_values[3],
            self.btn_clean,
            self.last_report,
            self.tray_hint,
            self.footer_hint,
            self.pause_label,
        ];
        let history_controls = [
            self.history_summary,
            self.history_list,
            self.btn_history_clear,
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
            self.chk_tray_click,
            self.chk_autostart,
            self.chk_auto_update,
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
        for hwnd in settings {
            show_control(hwnd, show_settings);
        }
        unsafe {
            let _ = InvalidateRect(Some(self.nav_home), None, true);
            let _ = InvalidateRect(Some(self.nav_history), None, true);
            let _ = InvalidateRect(Some(self.nav_settings), None, true);
        }
    }
}

pub fn layout(ui: &mut Ui, dpi: u32) {
    let dpi = if dpi < 48 { 96 } else { dpi };
    if ui.dpi != dpi {
        let old = std::mem::replace(&mut ui.fonts, Fonts::create(dpi));
        ui.dpi = dpi;
        ui.apply_fonts();
        old.delete();
    }
    let combo_h = scale_logical(260, dpi);

    place_rect(ui.nav_home, 16, 12, 88, 32, dpi);
    place_rect(ui.nav_history, 110, 12, 88, 32, dpi);
    place_rect(ui.nav_settings, 204, 12, 88, 32, dpi);

    // Home page.
    place_rect(ui.home_heading, 24, 64, 280, 24, dpi);
    place_rect(ui.admin_label, 300, 67, 156, 20, dpi);
    place_rect(ui.meter, 24, 94, 432, 126, dpi);
    let row_y = [238, 272, 306, 340];
    for (i, y) in row_y.into_iter().enumerate() {
        place_rect(ui.metric_names[i], 24, y, 140, 22, dpi);
        place_rect(ui.metric_values[i], 150, y, 306, 22, dpi);
    }
    place_rect(ui.btn_clean, 24, 392, 432, 46, dpi);
    place_rect(ui.last_report, 24, 446, 432, 22, dpi);
    place_rect(ui.tray_hint, 24, 488, 432, 20, dpi);
    place_rect(ui.footer_hint, 24, 514, 432, 18, dpi);
    place_rect(ui.pause_label, 24, 540, 432, 20, dpi);

    // History page.
    place_rect(ui.history_summary, 24, 64, 432, 22, dpi);
    place_rect(ui.history_list, 24, 96, 432, 420, dpi);
    place_rect(ui.btn_history_clear, 24, 528, 128, 32, dpi);
    if !ui.history_list.0.is_null() {
        for (index, width) in history_column_widths(dpi).into_iter().enumerate() {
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

    // Settings page: three group boxes.
    place_rect(ui.grp_auto, 16, 62, 448, 186, dpi);
    place_rect(ui.grp_targets, 16, 256, 448, 144, dpi);
    place_rect(ui.grp_general, 16, 408, 448, 178, dpi);

    let auto_rows = [84, 110, 136, 162, 188, 214];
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
        place_rect(chk, 28, y, 118, 22, dpi);
        move_control(cmb, 150, y - 2, 74, combo_h, dpi);
        place_rect(lbl, 232, y + 1, 200, 20, dpi);
    }
    let cache_y = auto_rows[4];
    place_rect(ui.chk_cache_purge, 28, cache_y, 130, 22, dpi);
    place_rect(ui.lbl_cache_prefix, 160, cache_y + 1, 46, 20, dpi);
    move_control(ui.cmb_cache_min, 204, cache_y - 2, 78, combo_h, dpi);
    place_rect(ui.lbl_cache_mid, 288, cache_y + 1, 48, 20, dpi);
    move_control(ui.cmb_free_max, 336, cache_y - 2, 86, combo_h, dpi);
    place_rect(ui.chk_fullscreen, 28, auto_rows[5], 424, 22, dpi);

    // Group 2 (targets): two columns.
    let target_rows = [280, 304, 328, 352];
    let left = [
        ui.chk_file_cache,
        ui.chk_ws_target,
        ui.chk_standby_low,
        ui.chk_registry,
    ];
    let right = [ui.chk_combine, ui.chk_standby_list, ui.chk_modified];
    for (i, y) in target_rows.into_iter().enumerate() {
        place_rect(left[i], 28, y, 204, 22, dpi);
        if let Some(&hwnd) = right.get(i) {
            place_rect(hwnd, 244, y, 208, 22, dpi);
        }
    }
    place_rect(ui.lbl_targets_note, 28, 376, 424, 18, dpi);

    // Group 3 (general).
    place_rect(ui.chk_tray_click, 28, 432, 420, 22, dpi);
    place_rect(ui.chk_autostart, 28, 456, 420, 22, dpi);
    place_rect(ui.chk_auto_update, 28, 480, 420, 22, dpi);
    place_rect(ui.lbl_version, 28, 512, 140, 20, dpi);
    place_rect(ui.btn_defaults, 214, 506, 100, 30, dpi);
    place_rect(ui.btn_update, 322, 506, 126, 30, dpi);
    place_rect(ui.lbl_update_status, 28, 542, 420, 20, dpi);

    unsafe {
        let _ = InvalidateRect(Some(ui.meter), None, false);
    }
}

pub fn get_dpi(hwnd: HWND) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi < 48 { 96 } else { dpi }
}

pub fn resize_main_window(hwnd: HWND, dpi: u32) {
    let style = main_window_style();
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: scale_logical(LOGICAL_WIDTH, dpi),
        bottom: scale_logical(LOGICAL_HEIGHT, dpi),
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, WINDOW_EX_STYLE(0), dpi);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn draw_nav_item(ui: &Ui, dis: &DRAWITEMSTRUCT) {
    unsafe {
        let hdc = dis.hDC;
        let id = dis.CtlID as usize;
        let selected = match id {
            ID_NAV_HOME => ui.page == Page::Home,
            ID_NAV_HISTORY => ui.page == Page::History,
            _ => ui.page == Page::Settings,
        };
        let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
        let bg = if selected {
            COLOR_ACCENT_SOFT
        } else if pressed {
            COLOR_PRESSED
        } else {
            COLOR_BG
        };
        let brush = CreateSolidBrush(bg);
        FillRect(hdc, &dis.rcItem, brush);
        let _ = DeleteObject(HGDIOBJ(brush.0));

        if selected {
            let line = RECT {
                left: dis.rcItem.left + 8,
                top: dis.rcItem.bottom - 3,
                right: dis.rcItem.right - 8,
                bottom: dis.rcItem.bottom - 1,
            };
            let accent = CreateSolidBrush(COLOR_ACCENT);
            FillRect(hdc, &line, accent);
            let _ = DeleteObject(HGDIOBJ(accent.0));
        }

        let old_font = SelectObject(hdc, HGDIOBJ(ui.fonts.nav.0));
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, if selected { COLOR_ACCENT } else { COLOR_MUTED });
        let title = match id {
            ID_NAV_HOME => "홈",
            ID_NAV_HISTORY => "기록",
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

unsafe extern "system" fn meter_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                paint_meter(hwnd, hdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn parent_app(hwnd: HWND) -> Option<*const App> {
    unsafe {
        let parent = GetParent(hwnd).ok()?;
        let ptr = GetWindowLongPtrW(parent, GWLP_USERDATA) as *const App;
        if ptr.is_null() { None } else { Some(ptr) }
    }
}

unsafe fn paint_meter(hwnd: HWND, hdc: HDC) {
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w <= 0 || h <= 0 {
            return;
        }

        let (pct, font, dpi) = match parent_app(hwnd) {
            Some(ptr) => {
                let app = &*ptr;
                let pct = app
                    .shared
                    .metrics
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .phys_pct();
                (pct, app.ui.fonts.big, app.ui.dpi.max(96))
            }
            None => (0.0, HFONT::default(), 96),
        };

        let mem = CreateCompatibleDC(Some(hdc));
        if mem.0.is_null() {
            return;
        }
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));

        let bg_brush = CreateSolidBrush(COLOR_BG);
        FillRect(mem, &rc, bg_brush);
        let _ = DeleteObject(HGDIOBJ(bg_brush.0));

        let track_h = scale_logical(24, dpi).min(h / 2).max(8);
        let margin = scale_logical(6, dpi);
        let top = (scale_logical(74, dpi)).min(h - track_h - 1).max(0);

        let color = if pct >= 90.0 {
            COLOR_RED
        } else if pct >= 70.0 {
            COLOR_ORANGE
        } else {
            COLOR_ACCENT
        };

        let old_font = if !font.0.is_null() {
            SelectObject(mem, HGDIOBJ(font.0))
        } else {
            HGDIOBJ::default()
        };
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, color);
        let mut pct_text: Vec<u16> = format_percent(pct).encode_utf16().collect();
        let mut text_rc = RECT {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: top.saturating_sub(2).max(rc.top + 1),
        };
        DrawTextW(
            mem,
            &mut pct_text,
            &mut text_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        if !old_font.0.is_null() {
            SelectObject(mem, old_font);
        }

        let null_pen = CreatePen(PS_NULL, 0, COLORREF(0));
        let old_pen = SelectObject(mem, HGDIOBJ(null_pen.0));

        let track_brush = CreateSolidBrush(COLOR_TRACK);
        let old_brush = SelectObject(mem, HGDIOBJ(track_brush.0));
        let _ = RoundRect(
            mem,
            margin,
            top,
            w - margin,
            top + track_h,
            track_h,
            track_h,
        );

        let inner = (w - 2 * margin).max(1);
        let fill = ((inner as f64 * pct.clamp(0.0, 100.0)) / 100.0).round() as i32;
        if fill > 0 {
            let fill_w = fill.max(track_h).min(inner);
            let fill_brush = CreateSolidBrush(color);
            let prev = SelectObject(mem, HGDIOBJ(fill_brush.0));
            let _ = RoundRect(
                mem,
                margin,
                top,
                margin + fill_w,
                top + track_h,
                track_h,
                track_h,
            );
            SelectObject(mem, prev);
            let _ = DeleteObject(HGDIOBJ(fill_brush.0));
        }

        SelectObject(mem, old_brush);
        SelectObject(mem, old_pen);
        let _ = DeleteObject(HGDIOBJ(track_brush.0));
        let _ = DeleteObject(HGDIOBJ(null_pen.0));

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
    }
}

unsafe fn set_font(hwnd: HWND, font: HFONT) {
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

fn show_control(hwnd: HWND, visible: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
    }
}

fn place_rect(hwnd: HWND, x: i32, y: i32, width: i32, height: i32, dpi: u32) {
    move_control(hwnd, x, y, width, height, dpi);
}

fn move_control(hwnd: HWND, x: i32, y: i32, width_logical: i32, height_logical: i32, dpi: u32) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner::{CleanKind, CleanReport};
    use crate::util::MIB;

    fn sample() -> Metrics {
        Metrics {
            total_phys: 32 * 1024 * MIB,
            avail_phys: 28 * 1024 * MIB,
            commit_total: 40 * 1024 * MIB,
            commit_used: 8 * 1024 * MIB,
            ws_total: 4 * 1024 * MIB,
            cached_bytes: 8 * 1024 * MIB,
        }
    }

    #[test]
    fn history_column_widths_scale_with_dpi_and_fit_client() {
        let w96 = history_column_widths(96);
        assert_eq!(w96, [120, 70, 80, 130]);
        let w120 = history_column_widths(120);
        assert_eq!(w120, [150, 88, 100, 163]);
        assert!(w96.iter().sum::<i32>() <= 432 - 20);
        assert!(w120.iter().sum::<i32>() <= scale_logical(432, 120) - 25);
    }

    #[test]
    fn manual_clean_balloon_lists_failed_targets() {
        let ok = CleanReport {
            kind: CleanKind::Full,
            freed_bytes: 128 * MIB,
            duration_ms: 1,
            succeeded: vec!["워킹 셋"],
            failed: vec![],
        };
        assert_eq!(
            manual_clean_balloon_text(&ok),
            "메모리 정리 완료 · 128 MB 확보"
        );
        let partial = CleanReport {
            failed: vec!["파일 캐시", "레지스트리 캐시"],
            ..ok
        };
        assert_eq!(
            manual_clean_balloon_text(&partial),
            "메모리 정리 완료 · 128 MB 확보\n일부 항목 실패: 파일 캐시, 레지스트리 캐시"
        );
    }

    #[test]
    fn formats_four_metric_rows() {
        let rows = metric_value_texts(&sample());
        assert_eq!(rows[0], "4,096 MB / 32,768 MB (12.5% 사용 중)");
        assert_eq!(rows[1], "8,192 MB / 40,960 MB (20.0% 사용 중)");
        assert_eq!(rows[2], "4,096 MB (12.5% 사용 중)");
        assert_eq!(rows[3], "8,192 MB (25.0% 사용 중)");
    }

    #[test]
    fn formats_last_report_for_manual_and_automatic_results() {
        let report = CleanReport {
            kind: CleanKind::Full,
            freed_bytes: 128 * MIB,
            duration_ms: 10,
            succeeded: vec!["워킹 셋"],
            failed: vec![],
        };
        assert_eq!(
            format_last_report(true, "14:03:09", &report),
            "마지막 정리: 14:03:09 · 128 MB 확보"
        );
        assert_eq!(
            format_last_report(false, "14:03:09", &report),
            "마지막 자동 정리: 14:03:09 · 128 MB 확보"
        );

        let partial = CleanReport {
            failed: vec!["레지스트리 캐시"],
            ..report.clone()
        };
        assert_eq!(
            format_last_report(true, "14:03:09", &partial),
            "마지막 정리: 14:03:09 · 128 MB 확보 (일부 항목 실패)"
        );

        let failed = CleanReport {
            freed_bytes: 0,
            succeeded: vec![],
            failed: vec!["파일 캐시"],
            ..report
        };
        assert_eq!(
            format_last_report(true, "14:03:09", &failed),
            "마지막 정리: 14:03:09 · 정리 실패"
        );
    }

    #[test]
    fn scales_logical_pixels_for_dpi() {
        assert_eq!(scale_logical(480, 96), 480);
        assert_eq!(scale_logical(480, 120), 600);
        assert_eq!(scale_logical(480, 144), 720);
        assert_eq!(scale_logical(5, 120), 6);
    }

    #[test]
    fn tray_hint_follows_tray_click_setting() {
        assert!(tray_hint_text(true).contains("바로"));
        assert!(tray_hint_text(false).contains("창"));
    }
}
