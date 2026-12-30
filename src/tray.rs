//! System tray icon (Shell_NotifyIcon v4), balloons and context menu.

use crate::app::App;
use crate::memory::Metrics;
use crate::util::{format_percent, wide};
use std::sync::atomic::Ordering;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFY_ICON_INFOTIP_FLAGS,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONDATAW_0, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetClassNameW, GetCursorPos, GetForegroundWindow,
    HICON, IDI_APPLICATION, IsWindow, LoadIconW, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, PostMessageW, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, WM_CONTEXTMENU, WM_NULL,
};
use windows::core::{PCWSTR, w};

pub const TRAY_ICON_ID: u32 = 1;
/// `NIN_KEYSELECT` (WM_USER + 1); not exported by windows-rs 0.101's Shell module.
const NIN_KEYSELECT: u32 = 1025;
/// Tooltip line shown while a clean is running.
pub const CLEANING_TIP_TEXT: &str = "정리 중...";

pub fn format_tooltip(m: &Metrics) -> String {
    format!(
        "DalbearCleaner\n실제 {} · 가상 {} · 워킹 셋 {}",
        format_percent(m.phys_pct()),
        format_percent(m.commit_pct()),
        format_percent(m.ws_pct())
    )
}

pub fn cleaning_tooltip() -> String {
    format!("DalbearCleaner\n{CLEANING_TIP_TEXT}")
}

/// Hover tooltip with an extra status line while auto clean is paused.
pub fn format_tooltip_with_pause(m: &Metrics, paused: bool) -> String {
    let mut tip = format_tooltip(m);
    if paused {
        tip.push_str("\n자동 정리 일시 중지됨");
    }
    tip
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Open = 1,
    CleanNow = 2,
    InstallUpdate = 3,
    CheckUpdate = 4,
    ToggleAutostart = 5,
    Exit = 6,
    ToggleAutoPause = 7,
    OpenDataFolder = 8,
    PurgeCache = 9,
    KeepAwake = 10,
    ClipboardOpen = 11,
    ClipboardPause = 12,
    NightPause = 13,
    ExportBackup = 14,
    ImportBackup = 15,
    OpenLog = 16,
}

impl TrayCommand {
    fn from_id(id: u32) -> Option<Self> {
        match id {
            1 => Some(Self::Open),
            2 => Some(Self::CleanNow),
            3 => Some(Self::InstallUpdate),
            4 => Some(Self::CheckUpdate),
            5 => Some(Self::ToggleAutostart),
            6 => Some(Self::Exit),
            7 => Some(Self::ToggleAutoPause),
            8 => Some(Self::OpenDataFolder),
            9 => Some(Self::PurgeCache),
            10 => Some(Self::KeepAwake),
            11 => Some(Self::ClipboardOpen),
            12 => Some(Self::ClipboardPause),
            13 => Some(Self::NightPause),
            14 => Some(Self::ExportBackup),
            15 => Some(Self::ImportBackup),
            16 => Some(Self::OpenLog),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Tray {
    hwnd: HWND,
    icon_normal: HICON,
    icon_cleaning: HICON,
    percent: Option<u8>,
    added: bool,
    last_tip: String,
}

fn current_hinstance() -> windows::Win32::Foundation::HINSTANCE {
    unsafe {
        GetModuleHandleW(None)
            .map(|m| windows::Win32::Foundation::HINSTANCE(m.0))
            .unwrap_or_default()
    }
}

impl Tray {
    pub fn new(hwnd: HWND) -> Self {
        let fallback = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() };
        let normal = load_resource_icon(1).unwrap_or(fallback);
        let cleaning = load_resource_icon(2).unwrap_or(fallback);
        Self {
            hwnd,
            icon_normal: normal,
            icon_cleaning: cleaning,
            percent: None,
            added: false,
            last_tip: String::new(),
        }
    }

    fn nid(&self, callback_message: u32) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uCallbackMessage: callback_message,
            ..Default::default()
        };
        nid.Anonymous = NOTIFYICONDATAW_0 {
            uVersion: NOTIFYICON_VERSION_4,
        };
        nid
    }

    fn nid_plain(&self, callback_message: u32) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uCallbackMessage: callback_message,
            ..Default::default()
        }
    }

    /// Register the tray icon. `tip` becomes the initial hover tooltip.
    /// Returns false when the shell rejects NIM_ADD (e.g. Explorer not ready).
    pub fn add(&mut self, callback_message: u32, tip: &str) -> bool {
        let mut nid = self.nid(callback_message);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.hIcon = self.icon_normal;
        copy_utf16(&mut nid.szTip, tip);
        let ok = unsafe {
            let ok = Shell_NotifyIconW(NIM_ADD, &nid).as_bool();
            if ok {
                let version_nid = self.nid(callback_message);
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &version_nid);
            }
            ok
        };
        if ok {
            self.percent = None;
            self.added = true;
            self.last_tip = tip.to_string();
        }
        ok
    }

    pub fn is_added(&self) -> bool {
        self.added
    }

    pub fn remove(&mut self) {
        if !self.added {
            return;
        }
        let nid = self.nid_plain(1);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        self.percent = None;
        self.added = false;
        self.last_tip.clear();
    }

    /// Re-register the icon after Explorer restarts (`TaskbarCreated`).
    pub fn readd(&mut self, callback_message: u32, tip: &str, cleaning: bool) -> bool {
        self.added = false;
        self.last_tip.clear();
        let ok = self.add(callback_message, tip);
        if ok && cleaning {
            self.set_state(true, tip);
        }
        ok
    }

    pub fn set_percent(&mut self, value: Option<u8>) {
        if self.percent == value || !self.added {
            return;
        }
        let dynamic = value.and_then(number_icon);
        let mut nid = self.nid_plain(0);
        nid.uFlags = NIF_ICON;
        nid.hIcon = dynamic.unwrap_or(self.icon_normal);
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
                self.percent = value.filter(|_| dynamic.is_some());
            }
            if let Some(icon) = dynamic {
                let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon);
            }
        }
    }
    pub fn set_tip(&mut self, tip: &str) {
        if !self.added || self.last_tip == tip {
            return;
        }
        let mut nid = self.nid_plain(0);
        nid.uFlags = NIF_TIP | NIF_SHOWTIP;
        copy_utf16(&mut nid.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
        self.last_tip = tip.to_string();
    }

    /// Switch between the normal (ID 1) and cleaning (ID 2) icons with a new tooltip.
    pub fn set_state(&mut self, cleaning: bool, tip: &str) {
        self.percent = None;
        if !self.added {
            return;
        }
        let icon = if cleaning {
            self.icon_cleaning
        } else {
            self.icon_normal
        };
        let mut nid = self.nid_plain(0);
        nid.uFlags = NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.hIcon = icon;
        copy_utf16(&mut nid.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
        self.last_tip = tip.to_string();
    }

    pub fn balloon(&mut self, title: &str, text: &str, flags: NOTIFY_ICON_INFOTIP_FLAGS) {
        if !self.added {
            return;
        }
        let mut nid = self.nid_plain(0);
        nid.uFlags = NIF_INFO;
        copy_utf16(&mut nid.szInfo, text);
        copy_utf16(&mut nid.szInfoTitle, title);
        nid.dwInfoFlags = flags;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }
}

fn number_icon(percent: u8) -> Option<HICON> {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    let digits = percent.min(100).to_string();
    let scale = if digits.len() == 3 { 2 } else { 4 };
    let left = (32 - (digits.len() * 4 - 1) * scale) / 2;
    let top = (32 - 5 * scale) / 2;
    let mut pixels = [match percent {
        90.. => 0xffc63636u32,
        70.. => 0xffa75508,
        _ => 0xff205ec7,
    }; 1024];
    for (n, digit) in digits.bytes().enumerate() {
        for (y, bits) in DIGITS[(digit - b'0') as usize].iter().enumerate() {
            for x in 0..3 {
                if bits & (4 >> x) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            pixels[(top + y * scale + dy) * 32 + left + (n * 4 + x) * scale + dx] =
                                0xffffffff;
                        }
                    }
                }
            }
        }
    }
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::CreateIcon(
            None,
            32,
            32,
            1,
            32,
            [0u8; 128].as_ptr(),
            pixels.as_ptr().cast(),
        )
        .ok()
    }
}
pub(crate) fn load_resource_icon(id: u16) -> Option<HICON> {
    unsafe { LoadIconW(Some(current_hinstance()), PCWSTR(id as usize as *const u16)).ok() }
}

fn copy_utf16(dst: &mut [u16], src: &str) {
    if dst.is_empty() {
        return;
    }
    let mut count = 0;
    for unit in src.encode_utf16() {
        if count + 1 >= dst.len() {
            break;
        }
        dst[count] = unit;
        count += 1;
    }
    dst[count] = 0;
}

/// Dispatch a tray callback message (NOTIFYICON_VERSION_4 layout).
pub fn handle_tray_event(app: &mut App, event: u32, x: i32, y: i32) {
    match event {
        NIN_SELECT | NIN_KEYSELECT => app.on_tray_left_click(),
        WM_CONTEXTMENU => {
            let foreground = unsafe { GetForegroundWindow() };
            let target = plausible_paste_target(app, foreground);
            show_context_menu(app, x, y, target);
        }
        NIN_BALLOONUSERCLICK => app.on_balloon_click(),
        _ => {}
    }
}

/// Use the pre-menu foreground window as the paste target, except for our own
/// windows and shell surfaces (taskbar, desktop).
fn plausible_paste_target(app: &App, hwnd: HWND) -> HWND {
    if hwnd.0.is_null() || hwnd == app.hwnd {
        return HWND::default();
    }
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    let name = String::from_utf16_lossy(&class[..len.max(0) as usize]);
    if name.starts_with("Shell_")
        || matches!(
            name.as_str(),
            "NotifyIconOverflowWindow" | "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow"
        )
    {
        HWND::default()
    } else {
        hwnd
    }
}

fn show_context_menu(app: &mut App, x: i32, y: i32, previous_foreground: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, TrayCommand::Open as usize, w!("열기"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            TrayCommand::ClipboardOpen as usize,
            w!("클립보드 기록"),
        );
        let (clipboard_enabled, clipboard_paused) = {
            let cfg = app.shared.config.lock().unwrap_or_else(|e| e.into_inner());
            (cfg.clipboard.enabled, app.shared.is_clipboard_paused())
        };
        let mut clipboard_pause_flags = if clipboard_paused {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        if !clipboard_enabled {
            clipboard_pause_flags |= MF_GRAYED;
        }
        let _ = AppendMenuW(
            menu,
            clipboard_pause_flags,
            TrayCommand::ClipboardPause as usize,
            w!("클립보드 기록 일시 정지"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let targets_enabled = app
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .targets
            .any_enabled();
        let clean_flags = if targets_enabled && !app.cleaning_in_progress() {
            MF_STRING
        } else {
            MF_STRING | MF_GRAYED
        };
        let _ = AppendMenuW(
            menu,
            clean_flags,
            TrayCommand::CleanNow as usize,
            w!("지금 정리"),
        );
        let cache_flags = if app.cleaning_in_progress() {
            MF_STRING | MF_GRAYED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(
            menu,
            cache_flags,
            TrayCommand::PurgeCache as usize,
            w!("스탠바이 캐시 비우기"),
        );
        let pause_flags = if app.shared.is_auto_paused() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(
            menu,
            pause_flags,
            TrayCommand::ToggleAutoPause as usize,
            w!("자동 정리 일시 중지"),
        );
        let keep_awake = app
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keep_awake
            .enabled;
        let keep_awake_flags = if keep_awake {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(
            menu,
            keep_awake_flags,
            TrayCommand::KeepAwake as usize,
            w!("PC 절전 방지"),
        );
        let (night_enabled, night_paused) = {
            let cfg = app.shared.config.lock().unwrap_or_else(|e| e.into_inner());
            (cfg.night_color.enabled, app.shared.is_night_color_paused())
        };
        let mut night_pause_flags = if night_paused {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        if !night_enabled {
            night_pause_flags |= MF_GRAYED;
        }
        let _ = AppendMenuW(
            menu,
            night_pause_flags,
            TrayCommand::NightPause as usize,
            w!("야간 색온도 일시 중지"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if let Some(label) = app.update_state.menu_install_label() {
            let label_w = wide(&label);
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                TrayCommand::InstallUpdate as usize,
                PCWSTR(label_w.as_ptr()),
            );
        }
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            TrayCommand::CheckUpdate as usize,
            w!("업데이트 확인"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            TrayCommand::OpenDataFolder as usize,
            w!("데이터 폴더 열기"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            TrayCommand::OpenLog as usize,
            w!("로그 보기"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            TrayCommand::ExportBackup as usize,
            w!("설정·기록 내보내기..."),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            TrayCommand::ImportBackup as usize,
            w!("설정·기록 가져오기..."),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let autostart_on = app
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .general
            .run_at_startup;
        let autostart_busy = app.shared.autostart_busy.load(Ordering::SeqCst);
        let flags = if autostart_on {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let flags = if autostart_busy {
            flags | MF_GRAYED
        } else {
            flags
        };
        let _ = AppendMenuW(
            menu,
            flags,
            TrayCommand::ToggleAutostart as usize,
            w!("Windows 시작 시 실행"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, TrayCommand::Exit as usize, w!("종료"));

        let (px, py) = if x == -1 || y == -1 || (x == 0 && y == 0) {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        } else {
            (x, y)
        };

        let _ = SetForegroundWindow(app.hwnd);
        let chosen = TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0,
            px,
            py,
            app.hwnd,
            None,
        );
        // MSDN: post a benign message so the menu dismisses correctly.
        let _ = PostMessageW(Some(app.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        // The modal menu loop can dispatch a shutdown/update-exit message.
        if app.shared.shutdown.load(Ordering::SeqCst) || !IsWindow(Some(app.hwnd)).as_bool() {
            return;
        }

        match TrayCommand::from_id(chosen.0 as u32) {
            Some(TrayCommand::Open) => app.show_window(),
            Some(TrayCommand::CleanNow) => app.request_clean(),
            Some(TrayCommand::PurgeCache) => app.request_cache_purge(),
            Some(TrayCommand::ToggleAutoPause) => app.toggle_auto_pause(),
            Some(TrayCommand::KeepAwake) => app.toggle_keep_awake(),
            Some(TrayCommand::NightPause) => app.toggle_night_color_pause(),
            Some(TrayCommand::ClipboardOpen) => {
                app.open_clipboard_window_with_target(previous_foreground)
            }
            Some(TrayCommand::ClipboardPause) => app.toggle_clipboard_pause(),
            Some(TrayCommand::InstallUpdate) => app.confirm_install_update(),
            Some(TrayCommand::CheckUpdate) => app.request_update_check_manual(),
            Some(TrayCommand::OpenDataFolder) => app.open_data_folder(),
            Some(TrayCommand::ExportBackup) => app.export_backup(),
            Some(TrayCommand::ImportBackup) => app.import_backup(),
            Some(TrayCommand::OpenLog) => app.open_log_window(),
            Some(TrayCommand::ToggleAutostart) => {
                let current = app
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .general
                    .run_at_startup;
                app.set_autostart(!current);
            }
            Some(TrayCommand::Exit) => app.request_exit(),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn number_icon_draws_upright() {
        use windows::Win32::Graphics::Gdi::*;
        use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx};
        unsafe {
            let icon = number_icon(2).unwrap();
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 32,
                    biHeight: -32,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, HGDIOBJ(bmp.0));
            DrawIconEx(dc, 0, 0, icon, 32, 32, 0, None, DI_NORMAL).unwrap();
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), 1024);
            let upper_right = pixels[12 * 32 + 20] & 0xffffff;
            let upper_left = pixels[12 * 32 + 12] & 0xffffff;
            SelectObject(dc, old);
            let _ = DeleteObject(HGDIOBJ(bmp.0));
            let _ = DeleteDC(dc);
            DestroyIcon(icon).unwrap();
            assert_eq!(upper_right, 0xffffff);
            assert_ne!(upper_left, 0xffffff);
        }
    }
    #[test]
    fn numeric_icons_cover_every_usage_value() {
        for pct in 0..=100 {
            let icon = number_icon(pct).expect("numeric icon");
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::DestroyIcon(icon).unwrap();
            }
        }
    }
    #[test]
    fn tooltip_shows_physical_commit_and_working_set_percentages() {
        let tip = format_tooltip(&sample());
        assert!(tip.contains("DalbearCleaner"));
        assert!(tip.contains("실제 12.5%"), "{tip}");
        assert!(tip.contains("가상 20.0%"), "{tip}");
        assert!(tip.contains("워킹 셋 12.5%"), "{tip}");
        assert!(tip.encode_utf16().count() < 128);
    }

    #[test]
    fn tooltip_stays_within_notify_data_limit_for_extremes() {
        let m = Metrics {
            total_phys: 64 * 1024 * MIB,
            avail_phys: 0,
            commit_total: 64 * 1024 * MIB,
            commit_used: 64 * 1024 * MIB,
            ws_total: 64 * 1024 * MIB,
            cached_bytes: 0,
        };
        let tip = format_tooltip(&m);
        assert!(
            tip.encode_utf16().count() < 128,
            "{} chars",
            tip.encode_utf16().count()
        );
        assert!(tip.contains("실제 100.0%"));
        assert!(tip.contains("가상 100.0%"));
        assert!(tip.contains("워킹 셋 100.0%"));
    }

    #[test]
    fn paused_tooltip_appends_status_and_stays_within_limit() {
        let m = sample();
        let normal = format_tooltip(&m);
        assert_eq!(format_tooltip_with_pause(&m, false), normal);
        let paused = format_tooltip_with_pause(&m, true);
        assert!(paused.starts_with(&normal));
        assert!(paused.ends_with("\n자동 정리 일시 중지됨"));
        assert!(paused.encode_utf16().count() < 128);
    }

    #[test]
    fn cleaning_tooltip_marks_cleaning_state() {
        let tip = cleaning_tooltip();
        assert!(tip.contains("DalbearCleaner"));
        assert!(tip.contains(CLEANING_TIP_TEXT));
        assert!(tip.encode_utf16().count() < 128);
    }

    #[test]
    fn tray_command_keep_awake_id_roundtrips() {
        assert_eq!(
            TrayCommand::from_id(TrayCommand::KeepAwake as u32),
            Some(TrayCommand::KeepAwake)
        );
        assert_eq!(TrayCommand::from_id(9), Some(TrayCommand::PurgeCache));
        assert_eq!(
            TrayCommand::from_id(TrayCommand::ClipboardOpen as u32),
            Some(TrayCommand::ClipboardOpen)
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::ClipboardPause as u32),
            Some(TrayCommand::ClipboardPause)
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::NightPause as u32),
            Some(TrayCommand::NightPause)
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::ExportBackup as u32),
            Some(TrayCommand::ExportBackup)
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::ImportBackup as u32),
            Some(TrayCommand::ImportBackup)
        );
        assert_eq!(
            TrayCommand::from_id(TrayCommand::OpenLog as u32),
            Some(TrayCommand::OpenLog)
        );
    }

    #[test]
    fn copies_strings_into_fixed_utf16_buffers() {
        let mut buf = [1u16; 6];
        copy_utf16(&mut buf, "가나다라마바사");
        assert_eq!(buf[0], '가' as u16);
        assert_eq!(buf[4], '마' as u16);
        assert_eq!(buf[5], 0);
        assert!(!buf.contains(&1));

        let mut empty = [7u16; 4];
        copy_utf16(&mut empty, "");
        assert_eq!(empty[0], 0);
    }
}
