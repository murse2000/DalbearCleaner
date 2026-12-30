//! Application state, window handlers, tray orchestration and settings actions.

mod engine;
mod shared;
mod update;
mod window;

use engine::spawn_engine;
pub use shared::{
    AutostartOutcome, CleanRequest, InstanceLock, Shared, SingleInstance, acquire_instance_lock,
    acquire_named_mutex, clear_history_with, commit_config,
};
pub use update::{BalloonKind, UpdateNotice, balloon_click_installs};
use window::confirm;
pub use window::run;

use crate::cleaner::{self, CleanKind};
use crate::clipboard::{self, ClipboardPayload, ReadOutcome};
use crate::clipboard_history::{self, ClipboardHistory};
use crate::config::{self, Config, ThemeMode, TrayClickAction};
use crate::history::{self, CleanHistory};
use crate::log;
use crate::memory::Sampler;
use crate::scheduler::{self, CleanAction, SchedulerState};
use crate::theme;
use crate::tray::{self, Tray};
use crate::ui::{self, Page, Ui};
use crate::updater::{self, AvailableUpdate, UpdateState};
use crate::util::{format_freed_phrase, local_datetime, local_time_hms, unix_now, wide};
use semver::Version;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    FillRect, HBRUSH, HDC, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::{
    GUID_CONSOLE_DISPLAY_STATE, GUID_SESSION_DISPLAY_STATUS,
};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODT_BUTTON};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::{NIIF_ERROR, NIIF_INFO, NOTIFY_ICON_INFOTIP_FLAGS, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CBN_SELCHANGE, CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW,
    DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, DispatchMessageW, EN_KILLFOCUS,
    GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW, IDC_ARROW, IDYES,
    IsDialogMessageW, KillTimer, LoadCursorW, LoadIconW, MB_ICONQUESTION, MB_YESNO, MSG,
    MessageBoxW, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL, PBT_APMRESUMESUSPEND,
    PBT_POWERSETTINGCHANGE, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SIZE_MINIMIZED, SW_HIDE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WINDOW_EX_STYLE,
    WM_CLIPBOARDUPDATE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_DRAWITEM, WM_ENDSESSION, WM_ERASEBKGND, WM_HOTKEY, WM_NCCREATE, WM_NEXTDLGCTL,
    WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASS_STYLES, WNDCLASSEXW, WTS_SESSION_UNLOCK,
};
use windows::core::{PCWSTR, w};

const WM_APP: u32 = 0x8000;
pub const WM_APP_HISTORY_UPDATED: u32 = WM_APP + 12;
pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_METRICS: u32 = WM_APP + 2;
pub const WM_APP_CLEAN_START: u32 = WM_APP + 3;
pub const WM_APP_CLEAN_DONE: u32 = WM_APP + 4;
pub const WM_APP_UPDATE: u32 = WM_APP + 5;
pub const WM_APP_UPDATE_EXIT: u32 = WM_APP + 6;
pub const WM_APP_AUTOSTART_DONE: u32 = WM_APP + 7;
pub const WM_APP_HISTORY_CLEARED: u32 = WM_APP + 8;
pub const WM_APP_CLIPBOARD_SYNC: u32 = WM_APP + 9;
pub const WM_APP_HOTKEY_SYNC: u32 = WM_APP + 10;
pub const WM_APP_CLIPBOARD_SAVE_FAILED: u32 = WM_APP + 11;

const TIMER_INSTALLED_NOTIFY: usize = 1;
const TIMER_TRAY_RETRY: usize = 2;
const TIMER_STARTUP_WARNING: usize = 3;
const TRAY_RETRY_ATTEMPTS: u32 = 10;
const SHOW_WINDOW_MESSAGE: windows::core::PCWSTR = w!("DalbearCleaner.ShowWindow");
const TASKBAR_CREATED_MESSAGE: windows::core::PCWSTR = w!("TaskbarCreated");

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppArgs {
    pub autostart: bool,
    pub updated_from: Option<String>,
}

impl AppArgs {
    /// Parse command-line arguments (including the executable name at index 0).
    pub fn parse(args: &[String]) -> Self {
        let mut out = Self::default();
        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "--autostart" => out.autostart = true,
                "--updated" if i + 1 < args.len() => {
                    out.updated_from = Some(args[i + 1].clone());
                    i += 1;
                }
                _ => {}
            }
            i += 1;
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClickBehavior {
    Clean,
    ShowWindow,
    Ignore,
}

pub fn tray_click_behavior(action: TrayClickAction, targets_enabled: bool) -> TrayClickBehavior {
    match (action, targets_enabled) {
        (TrayClickAction::Clean, true) => TrayClickBehavior::Clean,
        (TrayClickAction::Clean, false) => TrayClickBehavior::ShowWindow,
        (TrayClickAction::OpenWindow, _) => TrayClickBehavior::ShowWindow,
        (TrayClickAction::Nothing, _) => TrayClickBehavior::Ignore,
    }
}

pub fn restored_defaults(run_at_startup: bool) -> Config {
    let mut cfg = Config::default();
    cfg.general.run_at_startup = run_at_startup;
    cfg.normalize();
    cfg
}

pub struct App {
    pub(crate) shared: Arc<Shared>,
    pub(crate) hwnd: HWND,
    pub(crate) tray: Tray,
    pub(crate) ui: Ui,
    cleaning: bool,
    pending_exit: bool,
    pub(crate) update_state: UpdateState,
    update_notice: UpdateNotice,
    last_balloon: BalloonKind,
    startup_warning: Option<String>,
    tray_retry_count: u32,
    updated_from: Option<String>,
    autostart_arg: bool,
    show_request_msg: u32,
    taskbar_created_msg: u32,
    keep_awake_deadline: Option<Instant>,
    keep_awake_auto_retry_at: Option<Instant>,
    clipboard_window: ui::ClipboardWindow,
    hotkey_window: ui::HotkeyWindow,
    protect_window: ui::ClipboardProtectWindow,
    log_window: ui::LogWindow,
    clipboard_save_error_at: Option<Instant>,
    power_notify: Vec<HPOWERNOTIFY>,
    session_notify: bool,
}

impl App {
    fn new(
        config: Config,
        args: AppArgs,
        startup_warning: Option<String>,
        history: CleanHistory,
        clipboard: ClipboardHistory,
    ) -> Self {
        let shared = Arc::new(Shared::new(config));
        shared.start_clipboard_saver();
        *shared.history.lock().unwrap_or_else(|e| e.into_inner()) = history;
        *shared
            .clipboard_history
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = clipboard;
        Self {
            shared,
            hwnd: HWND::default(),
            tray: Tray::default(),
            ui: Ui::default(),
            cleaning: false,
            pending_exit: false,
            update_state: UpdateState::Idle,
            update_notice: UpdateNotice::new(),
            last_balloon: BalloonKind::Other,
            startup_warning,
            tray_retry_count: 0,
            updated_from: args.updated_from,
            autostart_arg: args.autostart,
            show_request_msg: 0,
            taskbar_created_msg: 0,
            keep_awake_deadline: None,
            keep_awake_auto_retry_at: None,
            clipboard_window: ui::ClipboardWindow::default(),
            hotkey_window: ui::HotkeyWindow::default(),
            protect_window: ui::ClipboardProtectWindow::default(),
            log_window: ui::LogWindow::default(),
            clipboard_save_error_at: None,
            power_notify: Vec::new(),
            session_notify: false,
        }
    }

    fn on_create(&mut self) -> LRESULT {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowTextW(
                self.hwnd,
                w!("DalbearCleaner"),
            );
        }
        if self.autostart_arg {
            log::info("자동 시작(--autostart)으로 실행됨");
        }

        self.show_request_msg = unsafe { RegisterWindowMessageW(SHOW_WINDOW_MESSAGE) };
        self.taskbar_created_msg = unsafe { RegisterWindowMessageW(TASKBAR_CREATED_MESSAGE) };
        self.register_power_notifications();

        self.tray = Tray::new(self.hwnd);
        let initial_tip = tray::format_tooltip_with_pause(
            &self.shared.current_metrics(),
            self.shared.is_auto_paused(),
        );
        if !self.tray.add(WM_APP_TRAY, &initial_tip) {
            log::warn("트레이 아이콘 등록 실패, 재시도 예약");
            self.schedule_tray_retry();
        }

        self.ui = ui::create(self.hwnd);
        self.clipboard_window.init(self.shared.clone(), self.hwnd);
        self.hotkey_window.init(self.shared.clone(), self.hwnd);
        self.protect_window.init(self.shared.clone(), self.hwnd);
        self.log_window.init(self.hwnd);
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_config(&cfg);
        let dark = theme::resolve(cfg.general.theme);
        self.apply_theme(dark);
        self.ui.update_update_state(&UpdateState::Idle);
        self.ui.set_tray_hint(cfg.general.tray_click_action);

        let dpi = ui::get_dpi(self.hwnd);
        ui::layout(&mut self.ui, dpi);
        ui::resize_main_window(self.hwnd, dpi, cfg.compact, false);
        self.ui.set_page(Page::Home);
        self.ui.update_cleaning(false);
        self.ui.apply_enabled(&cfg, false);
        self.sync_keep_awake(&cfg, true);
        self.update_clipboard_status();
        if let Err(err) = unsafe { AddClipboardFormatListener(self.hwnd) } {
            log::error(&format!("클립보드 감시 등록 실패: {err}"));
        }
        let initial = self.shared.current_metrics();
        self.ui.update_metrics(&initial);
        self.ui.set_last_report("아직 정리 기록이 없습니다");
        let history_snapshot = self
            .shared
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.refresh_history(&history_snapshot);

        if cfg.general.hotkey_enabled
            && let Err(err) = crate::hotkey::register(self.hwnd, &cfg.hotkeys.clean)
        {
            log::error(&format!("전역 단축키 등록 실패: {err}"));
            ui::set_check(self.ui.chk_hotkey, false);
            {
                let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                guard.general.hotkey_enabled = false;
                if let Err(save_err) = config::save(&guard) {
                    log::warn(&format!("설정 저장 실패: {save_err}"));
                }
            }
            self.balloon("전역 단축키 등록 실패", &err, NIIF_ERROR);
        }

        if cfg.clipboard.open_hotkey_enabled
            && let Err(err) = crate::hotkey::register_clipboard(self.hwnd, &cfg.hotkeys.clipboard)
        {
            log::error(&format!("클립보드 단축키 등록 실패: {err}"));
            ui::set_check(self.ui.chk_clipboard_hotkey, false);
            {
                let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                guard.clipboard.open_hotkey_enabled = false;
                if let Err(save_err) = config::save(&guard) {
                    log::warn(&format!("설정 저장 실패: {save_err}"));
                }
            }
            self.balloon("클립보드 단축키 등록 실패", &err, NIIF_ERROR);
        }

        if cfg.clipboard.pause_hotkey_enabled
            && let Err(err) =
                crate::hotkey::register_clipboard_pause(self.hwnd, &cfg.hotkeys.clipboard_pause)
        {
            log::error(&format!("클립보드 일시정지 단축키 등록 실패: {err}"));
            {
                let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                guard.clipboard.pause_hotkey_enabled = false;
                if let Err(save_err) = config::save(&guard) {
                    log::warn(&format!("설정 저장 실패: {save_err}"));
                }
            }
            self.balloon("클립보드 일시정지 단축키 등록 실패", &err, NIIF_ERROR);
        }

        if cfg.night_color.pause_hotkey_enabled
            && let Err(err) =
                crate::hotkey::register_night_pause(self.hwnd, &cfg.hotkeys.night_pause)
        {
            log::error(&format!("야간 일시정지 단축키 등록 실패: {err}"));
            ui::set_check(self.ui.chk_night_pause_hotkey, false);
            {
                let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                guard.night_color.pause_hotkey_enabled = false;
                if let Err(save_err) = config::save(&guard) {
                    log::warn(&format!("설정 저장 실패: {save_err}"));
                }
            }
            self.balloon("야간 일시정지 단축키 등록 실패", &err, NIIF_ERROR);
        }

        if self.updated_from.is_some() {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_INSTALLED_NOTIFY, 800, None);
            }
        }
        if self.startup_warning.is_some() {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_STARTUP_WARNING, 1200, None);
            }
        }

        spawn_engine(self.shared.clone());
        LRESULT(0)
    }

    pub fn show_window(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn on_tray_left_click(&mut self) {
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match tray_click_behavior(cfg.general.tray_click_action, cfg.targets.any_enabled()) {
            TrayClickBehavior::Clean => self.request_clean(),
            TrayClickBehavior::ShowWindow => self.show_window(),
            TrayClickBehavior::Ignore => {}
        }
    }

    pub fn on_balloon_click(&mut self) {
        let kind = self.last_balloon;
        self.last_balloon = BalloonKind::Other;
        if kind != BalloonKind::UpdateAvailable {
            return;
        }
        let state = self
            .shared
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if balloon_click_installs(kind, &state) {
            self.update_state = state;
            self.confirm_install_update();
        }
    }

    pub fn request_clean(&mut self) {
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if !cfg.targets.any_enabled() {
            return;
        }
        let _ = self.shared.request_manual_clean();
    }

    pub fn request_cache_purge(&mut self) {
        let _ = self.shared.request_clean_kind(CleanKind::CachePurge);
    }

    pub fn open_data_folder(&mut self) {
        let dir = config::data_dir();
        if let Err(err) = std::fs::create_dir_all(&dir) {
            log::error(&format!("데이터 폴더 생성 실패: {err}"));
            let text = format!("데이터 폴더를 만들지 못했습니다.\n{err}");
            self.balloon("데이터 폴더 열기 실패", &text, NIIF_ERROR);
            return;
        }
        let dir_w = wide(&dir.to_string_lossy());
        let result = unsafe {
            ShellExecuteW(
                Some(self.hwnd),
                w!("open"),
                PCWSTR(dir_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (result.0 as usize) <= 32 {
            log::error("데이터 폴더 열기 실패");
            self.balloon(
                "데이터 폴더 열기 실패",
                "탐색기로 데이터 폴더를 열지 못했습니다.",
                NIIF_ERROR,
            );
        }
    }

    pub fn toggle_auto_pause(&mut self) {
        let paused = self.shared.toggle_auto_pause();
        self.ui.set_auto_paused(paused);
        if !self.is_cleaning() {
            let metrics = self.shared.current_metrics();
            self.tray
                .set_tip(&tray::format_tooltip_with_pause(&metrics, paused));
        }
        log::info(if paused {
            "자동 정리 일시 중지"
        } else {
            "자동 정리 재개"
        });
    }

    pub fn set_hotkey_enabled(&mut self, want: bool) {
        let chord = self.config_snapshot().hotkeys.clean;
        if want {
            if let Err(err) = crate::hotkey::register(self.hwnd, &chord) {
                log::error(&format!("전역 단축키 등록 실패: {err}"));
                ui::set_check(self.ui.chk_hotkey, false);
                self.balloon("전역 단축키 등록 실패", &err, NIIF_ERROR);
                return;
            }
            if !self.update_config(|c| c.general.hotkey_enabled = true)
                && let Err(err) = crate::hotkey::unregister(self.hwnd)
            {
                log::error(&format!("전역 단축키 해제 실패: {err}"));
            }
        } else {
            if let Err(err) = crate::hotkey::unregister(self.hwnd) {
                log::error(&format!("전역 단축키 해제 실패: {err}"));
            }
            if !self.update_config(|c| c.general.hotkey_enabled = false)
                && let Err(err) = crate::hotkey::register(self.hwnd, &chord)
            {
                log::error(&format!("전역 단축키 재등록 실패: {err}"));
                // Re-registration failed after the save failure was rolled back.
                // Sync the checkbox, in-memory config and disk to the actual
                // (disabled) system state so they do not claim it is active.
                ui::set_check(self.ui.chk_hotkey, false);
                {
                    let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                    guard.general.hotkey_enabled = false;
                    if let Err(save_err) = config::save(&guard) {
                        log::warn(&format!("설정 저장 실패: {save_err}"));
                    }
                }
                self.balloon("전역 단축키 재등록 실패", &err, NIIF_ERROR);
            }
        }
    }

    pub fn set_autostart(&mut self, want: bool) {
        if !self.shared.begin_autostart_work() {
            // Another toggle is still running in the background.
            let current = self
                .shared
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .general
                .run_at_startup;
            ui::set_check(self.ui.chk_autostart, current);
            return;
        }
        ui::set_check(self.ui.chk_autostart, want);
        ui::enable_window(self.ui.chk_autostart, false);

        let worker_shared = self.shared.clone();
        let spawned = thread::Builder::new()
            .name("dalbear-autostart".into())
            .spawn(move || {
                let result = crate::autostart::set_enabled(want);
                worker_shared.complete_autostart_work(AutostartOutcome { want, result });
            });
        if spawned.is_err() {
            log::error("자동 시작 스레드 시작 실패");
            self.finish_autostart_outcome(AutostartOutcome {
                want,
                result: Err("자동 시작 스레드를 시작하지 못했습니다".into()),
            });
        }
    }

    fn on_autostart_done(&mut self) {
        let Some(outcome) = self.shared.take_autostart_outcome() else {
            return;
        };
        self.finish_autostart_outcome(outcome);
    }

    fn finish_autostart_outcome(&mut self, outcome: AutostartOutcome) {
        self.shared.autostart_busy.store(false, Ordering::SeqCst);
        ui::enable_window(self.ui.chk_autostart, true);
        match outcome.result {
            Ok(()) => {
                let mut candidate = self
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                candidate.general.run_at_startup = outcome.want;
                let saved = config::save(&candidate);
                if let Err(err) = commit_config(&self.shared, &candidate, saved) {
                    // The scheduled task itself changed, so keep this session in
                    // sync with it while telling the user persistence failed.
                    self.shared
                        .config
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .general
                        .run_at_startup = outcome.want;
                    self.notify_config_save_failure(&err);
                }
                ui::set_check(self.ui.chk_autostart, outcome.want);
                log::info(&format!(
                    "Windows 시작 시 실행 {}",
                    if outcome.want { "설정" } else { "해제" }
                ));
            }
            Err(err) => {
                log::error(&format!("자동 시작 설정 실패: {err}"));
                let current = self
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .general
                    .run_at_startup;
                ui::set_check(self.ui.chk_autostart, current);
                self.balloon("Windows 시작 시 실행 설정 실패", &err, NIIF_ERROR);
            }
        }
    }

    pub fn request_exit(&mut self) {
        if self.pending_exit {
            return;
        }
        let text = if self.is_cleaning() {
            "메모리 정리가 진행 중입니다.\n정리가 끝난 후 종료합니다.\n\n종료하시겠습니까?"
        } else {
            "DalbearCleaner를 종료하시겠습니까?\n\n종료하면 자동 정리와 트레이 아이콘이 중지됩니다."
        };
        if !confirm(self.hwnd, text, "DalbearCleaner 종료") {
            return;
        }
        // The modal dialog above dispatches WM_APP_CLEAN_DONE, so decide from
        // fresh state rather than the snapshot taken before showing it.
        if self.is_cleaning() {
            self.pending_exit = true;
            self.shared.shutdown.store(true, Ordering::SeqCst);
            log::info("정리 완료 후 종료 대기");
        } else {
            self.exit_app();
        }
    }

    fn is_cleaning(&self) -> bool {
        self.cleaning || self.shared.cleaning.load(Ordering::SeqCst)
    }

    pub(crate) fn cleaning_in_progress(&self) -> bool {
        self.is_cleaning()
    }

    fn exit_app(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        self.shared.wake();
        self.tray.remove();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn balloon(&mut self, title: &str, text: &str, flags: NOTIFY_ICON_INFOTIP_FLAGS) {
        self.last_balloon = BalloonKind::Other;
        self.tray.balloon(title, text, flags);
    }

    fn update_config(&mut self, change: impl FnOnce(&mut Config)) -> bool {
        let previous = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut candidate = previous.clone();
        change(&mut candidate);
        let saved = config::save(&candidate);
        if let Err(err) = commit_config(&self.shared, &candidate, saved) {
            // The control was already toggled by the user; put it back.
            self.notify_config_save_failure(&err);
            self.ui.apply_config(&previous);
            self.ui.apply_enabled(&previous, self.cleaning);
            self.ui.set_tray_hint(previous.general.tray_click_action);
            return false;
        }
        self.ui.apply_enabled(&candidate, self.cleaning);
        self.ui.set_tray_hint(candidate.general.tray_click_action);
        true
    }

    fn restore_defaults(&mut self) {
        let text = "자동 정리, 정리 항목, 일반 설정, 야간 색온도, 절전 방지, 클립보드 히스토리를 기본값으로 되돌리시겠습니까?\nWindows 시작 시 실행 설정은 유지됩니다.";
        if !confirm(self.hwnd, text, "기본값으로") {
            return;
        }
        let (
            previous_hotkey,
            previous_clipboard_hotkey,
            previous_clipboard_pause_hotkey,
            previous_night_pause_hotkey,
            candidate,
        ) = {
            let guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
            (
                guard.general.hotkey_enabled,
                guard.clipboard.open_hotkey_enabled,
                guard.clipboard.pause_hotkey_enabled,
                guard.night_color.pause_hotkey_enabled,
                restored_defaults(guard.general.run_at_startup),
            )
        };
        let saved = config::save(&candidate);
        if let Err(err) = commit_config(&self.shared, &candidate, saved) {
            self.notify_config_save_failure(&err);
            return;
        }
        if previous_hotkey
            && !candidate.general.hotkey_enabled
            && let Err(err) = crate::hotkey::unregister(self.hwnd)
        {
            log::error(&format!("전역 단축키 해제 실패: {err}"));
        }
        if previous_clipboard_hotkey
            && !candidate.clipboard.open_hotkey_enabled
            && let Err(err) = crate::hotkey::unregister_clipboard(self.hwnd)
        {
            log::error(&format!("클립보드 단축키 해제 실패: {err}"));
        }
        if previous_clipboard_pause_hotkey
            && !candidate.clipboard.pause_hotkey_enabled
            && let Err(err) = crate::hotkey::unregister_clipboard_pause(self.hwnd)
        {
            log::error(&format!("클립보드 일시정지 단축키 해제 실패: {err}"));
        }
        if previous_night_pause_hotkey
            && !candidate.night_color.pause_hotkey_enabled
            && let Err(err) = crate::hotkey::unregister_night_pause(self.hwnd)
        {
            log::error(&format!("야간 일시정지 단축키 해제 실패: {err}"));
        }
        if !candidate.night_color.enabled {
            self.shared.restore_night_color();
        }
        self.shared.set_night_color_paused(false);
        self.shared.set_clipboard_paused(false);
        self.ui.apply_config(&candidate);
        self.ui.apply_enabled(&candidate, self.cleaning);
        self.ui.set_tray_hint(candidate.general.tray_click_action);
        self.sync_keep_awake(&candidate, true);
        self.update_clipboard_status();
        self.hotkey_window.refresh_from_config();
        self.protect_window.refresh_from_config();
        self.apply_theme(theme::resolve(candidate.general.theme));
    }

    fn notify_config_save_failure(&mut self, err: &str) {
        log::error(&format!("설정 저장 실패: {err}"));
        let text = format!("설정을 저장하지 못했습니다.\n{err}");
        self.balloon("설정 저장 실패", &text, NIIF_ERROR);
    }

    fn config_snapshot(&self) -> Config {
        self.shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn keep_awake_remaining_seconds(&self) -> Option<u64> {
        self.keep_awake_deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()).as_secs())
    }

    fn sync_keep_awake(&mut self, cfg: &Config, reset_deadline: bool) {
        let state = &cfg.keep_awake;
        if state.enabled {
            if reset_deadline || (state.duration_minutes > 0 && self.keep_awake_deadline.is_none())
            {
                self.keep_awake_deadline =
                    crate::keep_awake::duration_seconds(state.duration_minutes)
                        .map(|secs| Instant::now() + Duration::from_secs(secs));
            } else if state.duration_minutes == 0 {
                self.keep_awake_deadline = None;
            }
        } else {
            self.keep_awake_deadline = None;
        }
        self.keep_awake_auto_retry_at = None;
        if let Err(err) = crate::keep_awake::apply(state.enabled, state.keep_display_on) {
            log::error(&format!("절전 방지 설정 실패: {err}"));
            self.balloon("절전 방지 설정 실패", &err, NIIF_ERROR);
        }
        self.ui
            .set_keep_awake_status(state.enabled, self.keep_awake_remaining_seconds());
    }

    fn sync_keep_awake_from_config(&mut self, reset_deadline: bool) {
        let cfg = self.config_snapshot();
        self.sync_keep_awake(&cfg, reset_deadline);
    }

    fn set_keep_awake_enabled(&mut self, want: bool) {
        if self.update_config(|c| c.keep_awake.enabled = want) {
            ui::set_check(self.ui.chk_keep_awake, want);
            self.sync_keep_awake_from_config(true);
        }
    }

    pub fn toggle_keep_awake(&mut self) {
        let current = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keep_awake
            .enabled;
        self.set_keep_awake_enabled(!current);
    }

    fn update_keep_awake_tick(&mut self) {
        let cfg = self.config_snapshot();
        if !cfg.keep_awake.enabled {
            return;
        }
        let now = Instant::now();
        if let Some(deadline) = self.keep_awake_deadline {
            if now >= deadline {
                if self.keep_awake_auto_retry_at.is_none_or(|t| now >= t) {
                    if self.update_config(|c| c.keep_awake.enabled = false) {
                        ui::set_check(self.ui.chk_keep_awake, false);
                        self.sync_keep_awake_from_config(true);
                        self.balloon(
                            "절전 방지 종료",
                            "설정한 유지 시간이 끝나 절전 방지를 해제했습니다.",
                            NIIF_INFO,
                        );
                    } else {
                        self.keep_awake_auto_retry_at = Some(now + Duration::from_secs(60));
                    }
                }
                return;
            }
            self.ui.set_keep_awake_status(
                true,
                Some(deadline.saturating_duration_since(now).as_secs()),
            );
        }
        if crate::keep_awake::should_release_for_battery(
            cfg.keep_awake.enabled,
            cfg.keep_awake.disable_on_battery,
            crate::keep_awake::on_battery(),
        ) && self.keep_awake_auto_retry_at.is_none_or(|t| now >= t)
        {
            if self.update_config(|c| c.keep_awake.enabled = false) {
                ui::set_check(self.ui.chk_keep_awake, false);
                self.sync_keep_awake_from_config(true);
                self.balloon(
                    "절전 방지 해제",
                    "배터리 사용 중으로 절전 방지를 자동 해제했습니다.",
                    NIIF_INFO,
                );
            } else {
                self.keep_awake_auto_retry_at = Some(now + Duration::from_secs(60));
            }
        }
    }

    fn update_clipboard_status(&self) {
        let cfg = self.config_snapshot();
        let count = self
            .shared
            .clipboard_history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .len();
        let paused = self.shared.is_clipboard_paused();
        ui::set_check(self.ui.chk_clipboard_pause, paused);
        self.ui
            .set_clipboard_status(cfg.clipboard.enabled, paused, count);
    }

    fn set_clipboard_paused(&mut self, paused: bool) {
        self.shared.set_clipboard_paused(paused);
        self.update_clipboard_status();
        log::info(if paused {
            "클립보드 기록 일시 정지"
        } else {
            "클립보드 기록 재개"
        });
    }

    pub fn toggle_clipboard_pause(&mut self) {
        let next = !self.shared.is_clipboard_paused();
        self.set_clipboard_paused(next);
    }

    pub fn toggle_clipboard_pause_hotkey(&mut self) {
        if self.config_snapshot().clipboard.enabled {
            self.toggle_clipboard_pause();
        }
    }

    pub fn toggle_night_color_pause(&mut self) {
        if !self.config_snapshot().night_color.enabled {
            return;
        }
        let next = !self.shared.is_night_color_paused();
        self.shared.set_night_color_paused(next);
        log::info(if next {
            "야간 색온도 일시 중지"
        } else {
            "야간 색온도 재개"
        });
    }

    fn set_night_pause_hotkey_enabled(&mut self, want: bool) {
        let chord = self.config_snapshot().hotkeys.night_pause;
        if want {
            if let Err(err) = crate::hotkey::register_night_pause(self.hwnd, &chord) {
                log::error(&format!("야간 일시정지 단축키 등록 실패: {err}"));
                ui::set_check(self.ui.chk_night_pause_hotkey, false);
                self.balloon("야간 일시정지 단축키 등록 실패", &err, NIIF_ERROR);
                return;
            }
            if !self.update_config(|c| c.night_color.pause_hotkey_enabled = true)
                && let Err(err) = crate::hotkey::unregister_night_pause(self.hwnd)
            {
                log::error(&format!("야간 일시정지 단축키 해제 실패: {err}"));
            }
        } else {
            if let Err(err) = crate::hotkey::unregister_night_pause(self.hwnd) {
                log::error(&format!("야간 일시정지 단축키 해제 실패: {err}"));
            }
            if !self.update_config(|c| c.night_color.pause_hotkey_enabled = false)
                && let Err(err) = crate::hotkey::register_night_pause(self.hwnd, &chord)
            {
                log::error(&format!("야간 일시정지 단축키 재등록 실패: {err}"));
                ui::set_check(self.ui.chk_night_pause_hotkey, false);
                {
                    let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                    guard.night_color.pause_hotkey_enabled = false;
                    if let Err(save_err) = config::save(&guard) {
                        log::warn(&format!("설정 저장 실패: {save_err}"));
                    }
                }
                self.balloon("야간 일시정지 단축키 재등록 실패", &err, NIIF_ERROR);
            }
        }
    }

    pub fn open_clipboard_window(&mut self) {
        self.clipboard_window.open();
    }

    pub fn open_clipboard_window_with_target(&mut self, target: HWND) {
        self.clipboard_window.open_with_target(target);
    }

    pub fn open_hotkey_window(&mut self) {
        self.hotkey_window.open();
    }

    pub fn open_protect_window(&mut self) {
        self.protect_window.open();
    }

    fn on_hotkey_sync(&mut self) {
        let cfg = self.config_snapshot();
        self.ui.set_clipboard_note(&cfg.hotkeys.clipboard.label());
        self.ui
            .set_night_pause_hotkey_text(&cfg.hotkeys.night_pause.label());
        self.protect_window.refresh_hotkey_labels();
    }

    fn cycle_theme(&mut self) {
        let current = self.config_snapshot().general.theme;
        let next = match current {
            ThemeMode::System => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::System,
        };
        if self.update_config(|c| c.general.theme = next) {
            self.apply_current_theme();
            log::info(match next {
                ThemeMode::System => "테마 변경: 시스템 설정 따름",
                ThemeMode::Light => "테마 변경: 라이트",
                ThemeMode::Dark => "테마 변경: 다크",
            });
        }
    }

    fn apply_current_theme(&mut self) {
        let mode = self.config_snapshot().general.theme;
        let dark = theme::resolve(mode);
        self.apply_theme(dark);
    }

    fn apply_theme(&mut self, dark: bool) {
        theme::set_dark(dark);
        theme::apply_process_mode(dark);
        self.ui.set_theme(dark);
        self.clipboard_window.set_theme(dark);
        self.hotkey_window.set_theme(dark);
        self.protect_window.set_theme(dark);
        self.log_window.set_theme(dark);
    }

    fn on_setting_change(&mut self) {
        if self.config_snapshot().general.theme == ThemeMode::System {
            let dark = theme::resolve(ThemeMode::System);
            if dark != theme::is_dark() {
                self.apply_theme(dark);
            }
        }
    }

    fn register_power_notifications(&mut self) {
        let recipient = HANDLE(self.hwnd.0);
        for setting in [GUID_CONSOLE_DISPLAY_STATE, GUID_SESSION_DISPLAY_STATUS] {
            match unsafe {
                RegisterPowerSettingNotification(recipient, &setting, DEVICE_NOTIFY_WINDOW_HANDLE)
            } {
                Ok(handle) => self.power_notify.push(handle),
                Err(err) => log::warn(&format!("디스플레이 전원 알림 등록 실패: {err}")),
            }
        }
        match unsafe { WTSRegisterSessionNotification(self.hwnd, NOTIFY_FOR_THIS_SESSION) } {
            Ok(()) => self.session_notify = true,
            Err(err) => log::warn(&format!("세션 알림 등록 실패: {err}")),
        }
    }

    pub(super) fn unregister_power_notifications(&mut self) {
        for handle in self.power_notify.drain(..) {
            let _ = unsafe { UnregisterPowerSettingNotification(handle) };
        }
        if self.session_notify {
            self.session_notify = false;
            let _ = unsafe { WTSUnRegisterSessionNotification(self.hwnd) };
        }
    }

    pub(super) fn on_power_broadcast(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let event = wparam.0 as u32;
        if matches!(
            event,
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL
        ) {
            self.shared.request_night_color_refresh();
            return;
        }
        if event != PBT_POWERSETTINGCHANGE || lparam.0 == 0 {
            return;
        }
        let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
        if setting.DataLength == 0 {
            return;
        }
        let is_display = setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE
            || setting.PowerSetting == GUID_SESSION_DISPLAY_STATUS;
        // Console/session display state: 0 = off, 1 = on, 2 = dimmed.
        if is_display && setting.Data[0] == 1 {
            self.shared.request_night_color_refresh();
        }
    }

    fn set_clipboard_hotkey_enabled(&mut self, want: bool) {
        let chord = self.config_snapshot().hotkeys.clipboard;
        if want {
            if let Err(err) = crate::hotkey::register_clipboard(self.hwnd, &chord) {
                log::error(&format!("클립보드 단축키 등록 실패: {err}"));
                ui::set_check(self.ui.chk_clipboard_hotkey, false);
                self.balloon("클립보드 단축키 등록 실패", &err, NIIF_ERROR);
                return;
            }
            if !self.update_config(|c| c.clipboard.open_hotkey_enabled = true)
                && let Err(err) = crate::hotkey::unregister_clipboard(self.hwnd)
            {
                log::error(&format!("클립보드 단축키 해제 실패: {err}"));
            }
        } else {
            if let Err(err) = crate::hotkey::unregister_clipboard(self.hwnd) {
                log::error(&format!("클립보드 단축키 해제 실패: {err}"));
            }
            if !self.update_config(|c| c.clipboard.open_hotkey_enabled = false)
                && let Err(err) = crate::hotkey::register_clipboard(self.hwnd, &chord)
            {
                log::error(&format!("클립보드 단축키 재등록 실패: {err}"));
                ui::set_check(self.ui.chk_clipboard_hotkey, false);
                {
                    let mut guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
                    guard.clipboard.open_hotkey_enabled = false;
                    if let Err(save_err) = config::save(&guard) {
                        log::warn(&format!("설정 저장 실패: {save_err}"));
                    }
                }
                self.balloon("클립보드 단축키 재등록 실패", &err, NIIF_ERROR);
            }
        }
    }

    fn on_clipboard_save_failed(&mut self) {
        let err = self
            .shared
            .clipboard_save_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let Some(err) = err else {
            return;
        };
        log::error(&format!("클립보드 기록 저장 실패: {err}"));
        let now = Instant::now();
        if self
            .clipboard_save_error_at
            .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(60))
        {
            self.clipboard_save_error_at = Some(now);
            self.balloon(
                "클립보드 기록 저장 실패",
                &format!("클립보드 기록을 저장하지 못했습니다.\n{err}"),
                NIIF_ERROR,
            );
        }
    }

    fn prune_clipboard(&mut self) {
        let cfg = self.config_snapshot();
        let now = unix_now();
        let snapshot = {
            let mut guard = self
                .shared
                .clipboard_history
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.prune(now, cfg.clipboard.retention_days, cfg.clipboard.max_items);
            guard.enforce_image_limit(cfg.clipboard.image_max_items);
            guard.enforce_budget();
            guard.clone()
        };
        self.shared.schedule_clipboard_save(snapshot);
        self.clipboard_window.refresh_if_visible();
        self.update_clipboard_status();
    }

    fn on_clipboard_update(&mut self) {
        let cfg = self.config_snapshot();
        if !cfg.clipboard.enabled || self.shared.is_clipboard_paused() {
            return;
        }
        let seq = unsafe { GetClipboardSequenceNumber() };
        let ignored = self.shared.clipboard_ignore_seq.load(Ordering::SeqCst);
        if ignored != 0 {
            if ignored == seq {
                return;
            }
            self.shared.clipboard_ignore_seq.store(0, Ordering::SeqCst);
        }
        if clipboard::is_excluded_process(&cfg.clipboard.excluded_apps) {
            log::info("제외 앱에서 복사한 내용은 기록하지 않음");
            return;
        }
        enum CapturedPayload {
            Text(String),
            Files(Vec<String>),
            Image(crate::clipboard_history::ClipboardImage),
        }
        let payload = match clipboard::read(self.hwnd) {
            ReadOutcome::Payload(ClipboardPayload::Text(text)) => {
                let had_sensitive = clipboard_history::is_sensitive_text(&text);
                if had_sensitive && !cfg.clipboard.mask_sensitive {
                    log::info("민감한 숫자 패턴이 포함된 클립보드 내용은 기록하지 않음");
                    return;
                }
                let mut text = if had_sensitive {
                    match clipboard_history::mask_sensitive_text(&text) {
                        Some(masked) => masked,
                        None => {
                            log::warn("민감 정보 마스킹에 실패해 클립보드 내용을 기록하지 않음");
                            return;
                        }
                    }
                } else {
                    text
                };
                if cfg.clipboard.mask_financial
                    && let Some(masked) = clipboard_history::mask_financial_text(&text)
                {
                    text = masked;
                }
                if !cfg.clipboard.sensitive_words.is_empty()
                    && let Some(masked) =
                        clipboard_history::mask_custom_words(&text, &cfg.clipboard.sensitive_words)
                {
                    text = masked;
                }
                CapturedPayload::Text(text)
            }
            ReadOutcome::Payload(ClipboardPayload::Files(files)) => CapturedPayload::Files(files),
            ReadOutcome::Payload(ClipboardPayload::Image(dib)) => {
                let limit = cfg.clipboard.image_max_mb as usize * 1024 * 1024;
                match crate::clipboard_image::dib_to_png_image_with_limit(&dib, limit) {
                    Ok(image) => CapturedPayload::Image(image),
                    Err(err) => {
                        log::warn(&format!("클립보드 이미지 기록 건너뜀: {err}"));
                        return;
                    }
                }
            }
            ReadOutcome::Empty => return,
            ReadOutcome::Excluded => {
                log::info("제외된 클립보드 내용은 기록하지 않음");
                return;
            }
        };
        let time = local_datetime();
        let now = unix_now();
        let snapshot = {
            let mut guard = self
                .shared
                .clipboard_history
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let added = match payload {
                CapturedPayload::Text(text) => guard.push_text(&text, &time, now),
                CapturedPayload::Files(files) => guard.push_files(&files, &time, now),
                CapturedPayload::Image(image) => guard.push_image(image, &time, now),
            };
            if !added {
                return;
            }
            guard.prune(now, cfg.clipboard.retention_days, cfg.clipboard.max_items);
            guard.enforce_image_limit(cfg.clipboard.image_max_items);
            guard.enforce_budget();
            guard.clone()
        };
        self.shared.schedule_clipboard_save(snapshot);
        self.update_clipboard_status();
        self.clipboard_window.refresh_if_visible();
    }

    fn on_clipboard_sync(&mut self) {
        self.prune_clipboard();
    }

    pub fn open_log_window(&mut self) {
        self.log_window.open();
    }

    pub fn export_backup(&mut self) {
        let Some(path) = crate::backup::choose_export_path(self.hwnd) else {
            return;
        };
        let cfg = self.config_snapshot();
        let history = self
            .shared
            .clipboard_history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let prompt = wide(
            "백업을 암호화하여 저장하시겠습니까?\n\n예: 현재 Windows 계정에서만 복호화할 수 있습니다(권장).\n아니오: 평문 JSON으로 저장합니다.",
        );
        let title = wide("백업 내보내기");
        let encrypted = unsafe {
            MessageBoxW(
                Some(self.hwnd),
                PCWSTR(prompt.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_YESNO | MB_ICONQUESTION,
            ) == IDYES
        };
        let result = if encrypted {
            crate::backup::encrypted_blob(&cfg, &history)
        } else {
            crate::backup::plain_json(&cfg, &history)
        }
        .and_then(|bytes| crate::backup::write_file(&path, &bytes));
        match result {
            Ok(()) => {
                log::info(&format!("백업 내보내기 완료: {}", path.display()));
                self.balloon(
                    "백업 내보내기 완료",
                    &format!("설정과 클립보드 기록을 저장했습니다.\n{}", path.display()),
                    NIIF_INFO,
                );
            }
            Err(err) => {
                log::error(&format!("백업 내보내기 실패: {err}"));
                self.balloon(
                    "백업 내보내기 실패",
                    &format!("백업을 저장하지 못했습니다.\n{err}"),
                    NIIF_ERROR,
                );
            }
        }
    }

    pub fn import_backup(&mut self) {
        let Some(path) = crate::backup::choose_import_path(self.hwnd) else {
            return;
        };
        let backup = match crate::backup::read_file(&path) {
            Ok(backup) => backup,
            Err(err) => {
                log::error(&format!("백업 가져오기 실패: {err}"));
                self.balloon(
                    "백업 가져오기 실패",
                    &format!("백업을 읽지 못했습니다.\n{err}"),
                    NIIF_ERROR,
                );
                return;
            }
        };
        if !confirm(
            self.hwnd,
            "백업의 설정과 클립보드 기록으로 덮어쓰시겠습니까?\n현재 설정과 기록은 사라지며, Windows 시작 시 실행 설정은 유지됩니다.",
            "백업 가져오기",
        ) {
            return;
        }
        let current_autostart = self.config_snapshot().general.run_at_startup;
        let mut new_cfg = backup.config;
        new_cfg.general.run_at_startup = current_autostart;
        new_cfg.normalize();
        let new_history = backup.clipboard;

        self.shared.shutdown_clipboard_saver();
        let save_result =
            clipboard_history::save(&new_history).and_then(|_| config::save(&new_cfg));
        if let Err(err) = save_result {
            log::error(&format!("백업 가져오기 저장 실패: {err}"));
            self.shared.start_clipboard_saver();
            self.balloon(
                "백업 가져오기 실패",
                &format!("백업을 저장하지 못했습니다.\n{err}"),
                NIIF_ERROR,
            );
            return;
        }
        *self
            .shared
            .clipboard_history
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = new_history;
        *self.shared.config.lock().unwrap_or_else(|e| e.into_inner()) = new_cfg;
        self.shared.clipboard_ignore_seq.store(0, Ordering::SeqCst);
        self.shared.start_clipboard_saver();
        self.shared.set_clipboard_paused(false);
        self.shared.set_night_color_paused(false);
        self.sync_hotkeys_with_config();
        let cfg = self.config_snapshot();
        self.shared.restore_night_color();
        self.ui.apply_config(&cfg);
        self.ui.apply_enabled(&cfg, self.cleaning);
        self.ui.set_tray_hint(cfg.general.tray_click_action);
        self.sync_keep_awake(&cfg, true);
        self.update_clipboard_status();
        self.clipboard_window.refresh_if_visible();
        self.hotkey_window.refresh_from_config();
        self.protect_window.refresh_from_config();
        self.apply_theme(theme::resolve(cfg.general.theme));
        log::info(&format!("백업 가져오기 완료: {}", path.display()));
        self.balloon(
            "백업 가져오기 완료",
            "설정과 클립보드 기록을 가져왔습니다.",
            NIIF_INFO,
        );
    }

    /// Re-register all global hotkeys from the current in-memory config.
    fn sync_hotkeys_with_config(&mut self) {
        let _ = crate::hotkey::unregister(self.hwnd);
        let _ = crate::hotkey::unregister_clipboard(self.hwnd);
        let _ = crate::hotkey::unregister_clipboard_pause(self.hwnd);
        let _ = crate::hotkey::unregister_night_pause(self.hwnd);
        let mut changed = false;
        {
            let mut cfg = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
            if cfg.general.hotkey_enabled
                && crate::hotkey::register(self.hwnd, &cfg.hotkeys.clean).is_err()
            {
                cfg.general.hotkey_enabled = false;
                changed = true;
            }
            if cfg.clipboard.open_hotkey_enabled
                && crate::hotkey::register_clipboard(self.hwnd, &cfg.hotkeys.clipboard).is_err()
            {
                cfg.clipboard.open_hotkey_enabled = false;
                changed = true;
            }
            if cfg.clipboard.pause_hotkey_enabled
                && crate::hotkey::register_clipboard_pause(self.hwnd, &cfg.hotkeys.clipboard_pause)
                    .is_err()
            {
                cfg.clipboard.pause_hotkey_enabled = false;
                changed = true;
            }
            if cfg.night_color.pause_hotkey_enabled
                && crate::hotkey::register_night_pause(self.hwnd, &cfg.hotkeys.night_pause).is_err()
            {
                cfg.night_color.pause_hotkey_enabled = false;
                changed = true;
            }
            if changed && let Err(err) = config::save(&cfg) {
                log::warn(&format!("설정 저장 실패: {err}"));
            }
        }
        let cfg = self.config_snapshot();
        self.ui.apply_config(&cfg);
        self.ui.apply_enabled(&cfg, self.cleaning);
    }

    fn commit_night_latitude(&mut self) {
        match self.ui.night_latitude() {
            Some(lat) => {
                let cfg = self
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if (cfg.night_color.latitude - lat).abs() > 1e-9 {
                    self.update_config(|c| c.night_color.latitude = lat);
                } else {
                    self.ui.apply_config(&cfg);
                }
            }
            None => {
                let cfg = self
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                self.ui.apply_config(&cfg);
                self.balloon(
                    "야간 위치 입력 오류",
                    "위도는 -90~90 사이의 숫자로 입력해 주세요.",
                    NIIF_ERROR,
                );
            }
        }
    }

    fn commit_night_longitude(&mut self) {
        match self.ui.night_longitude() {
            Some(lon) => {
                let cfg = self
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if (cfg.night_color.longitude - lon).abs() > 1e-9 {
                    self.update_config(|c| c.night_color.longitude = lon);
                } else {
                    self.ui.apply_config(&cfg);
                }
            }
            None => {
                let cfg = self
                    .shared
                    .config
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                self.ui.apply_config(&cfg);
                self.balloon(
                    "야간 위치 입력 오류",
                    "경도는 -180~180 사이의 숫자로 입력해 주세요.",
                    NIIF_ERROR,
                );
            }
        }
    }

    fn clear_history(&mut self) {
        if !confirm(self.hwnd, "정리 기록을 모두 지우시겠습니까?", "기록 지우기")
        {
            return;
        }
        if !self.shared.begin_history_clear() {
            return;
        }
        self.ui.set_history_clear_enabled(false);
    }

    fn on_history_cleared(&mut self) {
        self.ui.set_history_clear_enabled(true);
        match self.shared.finish_history_clear() {
            Some(Ok(snapshot)) => {
                self.ui.refresh_history(&snapshot);
            }
            Some(Err(err)) => {
                log::error(&format!("정리 기록 저장 실패: {err}"));
                let snapshot = self
                    .shared
                    .history
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                self.ui.refresh_history(&snapshot);
                let text = format!("정리 기록을 저장하지 못했습니다.\n{err}");
                self.balloon("기록 저장 실패", &text, NIIF_ERROR);
            }
            None => {
                let snapshot = self
                    .shared
                    .history
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                self.ui.refresh_history(&snapshot);
            }
        }
    }

    fn widget(&mut self, mini: bool) {
        use windows::Win32::UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
        };
        self.ui
            .set_page(if mini { Page::Widget } else { Page::Home });
        let dpi = ui::get_dpi(self.hwnd);
        ui::resize_main_window(self.hwnd, dpi, self.config_snapshot().compact, mini);
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(if mini { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        ui::layout(&mut self.ui, dpi);
    }
    fn save_advanced(&mut self, night: bool) {
        let mut cfg = self.config_snapshot();
        let previous = cfg.smart.clone();
        self.ui.advanced.read(&mut cfg, night);
        if cfg.smart == previous {
            return;
        }
        if self.update_config(|c| c.smart = cfg.smart) {
            self.ui.advanced.note(night, "자동 저장됨");
            if night {
                *self
                    .shared
                    .preview
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                self.shared.request_night_color_refresh();
            }
        } else {
            let old = self.config_snapshot();
            self.ui.advanced.open(&old);
            self.ui.advanced.note(night, "저장 실패 · 이전 값 복구");
        }
    }
    fn on_command(&mut self, wparam: WPARAM, _lparam: LPARAM) {
        let id = wparam.0 & 0xFFFF;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;

        use ui::advanced as adv;
        const PRESETS: &str = "ollama.exe,lm studio.exe,llama-server.exe,studio64.exe,unity.exe,rustc.exe,blender.exe,ffmpeg.exe";
        match id {
            adv::CARDS if code == BN_CLICKED => {
                let metrics = self.shared.current_metrics();
                let details = ui::metric_value_texts(&metrics)
                    .into_iter()
                    .zip(["실제 메모리", "가상 메모리", "워킹 셋", "캐시"])
                    .map(|(value, label)| format!("{label}   {value}"))
                    .collect::<Vec<_>>()
                    .join("\r\n");
                unsafe {
                    MessageBoxW(
                        Some(self.hwnd),
                        PCWSTR(wide(&details).as_ptr()),
                        w!("메모리 상세"),
                        windows::Win32::UI::WindowsAndMessaging::MB_OK,
                    );
                }
            }
            adv::CHART if code == BN_CLICKED => self.ui.set_page(Page::History),
            adv::RUN if code == BN_CLICKED => self.request_clean(),
            adv::MINI | adv::OPEN_MINI if code == BN_CLICKED => self.widget(true),
            adv::EXPAND if code == BN_CLICKED => self.widget(false),
            adv::COMPACT | adv::NUMERIC if code == BN_CLICKED => {
                let value = ui::is_checked(self.ui.advanced.get(id));
                if self.update_config(|c| {
                    if id == adv::COMPACT {
                        c.compact = value
                    } else {
                        c.numeric_tray = value
                    }
                }) {
                    if id == adv::COMPACT {
                        ui::resize_main_window(self.hwnd, ui::get_dpi(self.hwnd), value, false);
                    } else {
                        self.on_metrics();
                    }
                } else {
                    ui::set_check(self.ui.advanced.get(id), !value);
                }
            }
            adv::QUERY
                if code == windows::Win32::UI::WindowsAndMessaging::EN_CHANGE
                    && self.ui.page == Page::Search =>
            {
                self.ui.advanced.filter()
            }
            adv::HIT..=adv::END if code == BN_CLICKED => {
                let target = adv::MATCHES[id - adv::HIT].1;
                self.on_command(WPARAM(target), LPARAM(0));
            }
            adv::SORT if code == CBN_SELCHANGE => self.on_metrics(),
            adv::ROW..=adv::LAST if code == BN_CLICKED => {
                if let Some(p) = self.ui.advanced.rows.get(id - adv::ROW) {
                    self.ui.advanced.add_apps(false, &p.name);
                    self.save_advanced(false);
                }
            }
            adv::RANGE if code == CBN_SELCHANGE => {
                self.ui.advanced.stats(
                    &self
                        .shared
                        .history
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()),
                );
            }
            adv::MAP if code == BN_CLICKED => {
                self.ui.advanced.next_monitor();
                self.ui.advanced.select(&self.config_snapshot());
            }
            adv::OFFSET if code == CBN_SELCHANGE => {
                self.save_advanced(true);
                self.ui.advanced.select(&self.config_snapshot());
            }
            adv::APPS | adv::EXCEPTIONS
                if code == EN_KILLFOCUS && matches!(self.ui.page, Page::Smart | Page::Displays) =>
            {
                self.save_advanced(id == adv::EXCEPTIONS)
            }
            adv::PROTECT | adv::ADAPTIVE if code == BN_CLICKED => self.save_advanced(false),
            adv::SMART | adv::DISPLAY | adv::STATS | adv::SEARCH if code == BN_CLICKED => {
                let cfg = self.config_snapshot();
                self.ui.advanced.open(&cfg);
                self.ui.advanced.stats(
                    &self
                        .shared
                        .history
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()),
                );
                self.ui.set_page(match id {
                    adv::SEARCH => Page::Search,
                    adv::SMART => Page::Smart,
                    adv::DISPLAY => Page::Displays,
                    _ => Page::Stats,
                });
                if id == adv::SEARCH {
                    self.ui.advanced.filter();
                    unsafe {
                        let _ = SetFocus(Some(self.ui.advanced.get(adv::QUERY)));
                    }
                }
                if id == adv::SMART {
                    self.on_metrics();
                }
            }
            adv::MONITOR if code == CBN_SELCHANGE => {
                self.ui
                    .advanced
                    .select(&self.shared.config.lock().unwrap_or_else(|e| e.into_inner()));
                self.ui.advanced.note(true, "보정값 변경 시 자동 저장");
            }
            adv::PICK | adv::EXCEPT if code == BN_CLICKED => {
                if let Some(name) = ui::pick_running_app(self.hwnd) {
                    self.ui.advanced.add_apps(id == adv::EXCEPT, &name);
                    self.save_advanced(id == adv::EXCEPT);
                }
            }
            adv::PRESETS if code == BN_CLICKED => {
                self.ui.advanced.add_apps(false, PRESETS);
                self.save_advanced(false);
            }
            adv::PREVIEW if code == BN_CLICKED => {
                if self.shared.is_night_color_paused() {
                    self.ui.advanced.note(true, "야간 일시 정지를 해제하세요");
                } else if let Some((key, k)) = self.ui.advanced.offset() {
                    let evening = self
                        .shared
                        .config
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .night_color
                        .night_kelvin;
                    *self
                        .shared
                        .preview
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some((
                        key,
                        evening as i32 + k,
                        Instant::now() + Duration::from_secs(10),
                    ));
                    self.shared.request_night_color_refresh();
                    self.ui.advanced.note(true, "10초 후 일정으로 돌아갑니다");
                }
            }
            ui::ID_NAV_HOME => {
                if code == BN_CLICKED {
                    self.ui.set_page(Page::Home);
                }
            }
            ui::ID_NAV_SETTINGS => {
                if code == BN_CLICKED {
                    self.ui.set_page(Page::Settings);
                }
            }
            ui::ID_NAV_HISTORY => {
                if code == BN_CLICKED {
                    self.ui.set_page(Page::History);
                }
            }
            ui::ID_NAV_NIGHT => {
                if code == BN_CLICKED {
                    self.ui.set_page(Page::Night);
                }
            }
            ui::ID_NAV_TOOLS => {
                if code == BN_CLICKED {
                    self.ui.set_page(Page::Tools);
                }
            }
            ui::ID_BTN_HISTORY_CLEAR => {
                if code == BN_CLICKED {
                    self.clear_history();
                }
            }
            ui::ID_BTN_CLEAN => {
                if code == BN_CLICKED {
                    self.request_clean();
                }
            }
            ui::ID_CHK_PHYSICAL => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_physical);
                    self.update_config(|c| c.auto_clean.physical_percent_enabled = v);
                }
            }
            ui::ID_CHK_PAGEFILE => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_pagefile);
                    self.update_config(|c| c.auto_clean.pagefile_percent_enabled = v);
                }
            }
            ui::ID_CHK_WORKING_SET => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_working_set);
                    self.update_config(|c| c.auto_clean.working_set_percent_enabled = v);
                }
            }
            ui::ID_CHK_INTERVAL => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_interval);
                    self.update_config(|c| c.auto_clean.interval_enabled = v);
                }
            }
            ui::ID_CHK_CACHE_PURGE => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_cache_purge);
                    self.update_config(|c| c.auto_clean.cache_purge_enabled = v);
                }
            }
            ui::ID_CHK_FULLSCREEN => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_fullscreen);
                    self.update_config(|c| c.auto_clean.skip_fullscreen = v);
                }
            }
            ui::ID_CMB_PHYSICAL => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_physical_percent()
                {
                    self.update_config(|c| c.auto_clean.physical_percent = v);
                }
            }
            ui::ID_CMB_PAGEFILE => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_pagefile_percent()
                {
                    self.update_config(|c| c.auto_clean.pagefile_percent = v);
                }
            }
            ui::ID_CMB_WORKING_SET => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_working_set_percent()
                {
                    self.update_config(|c| c.auto_clean.working_set_percent = v);
                }
            }
            ui::ID_CMB_INTERVAL => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_interval_minutes()
                {
                    self.update_config(|c| c.auto_clean.interval_minutes = v);
                }
            }
            ui::ID_CMB_CACHE_MIN => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_cache_min_mb()
                {
                    self.update_config(|c| c.auto_clean.cache_min_mb = v);
                }
            }
            ui::ID_CMB_FREE_MAX => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_free_max_mb()
                {
                    self.update_config(|c| c.auto_clean.free_max_mb = v);
                }
            }
            ui::ID_CHK_FILE_CACHE => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_file_cache);
                    self.update_config(|c| c.targets.file_cache = v);
                }
            }
            ui::ID_CHK_WS_TARGET => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_ws_target);
                    self.update_config(|c| c.targets.working_set = v);
                }
            }
            ui::ID_CHK_STANDBY_LOW => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_standby_low);
                    self.update_config(|c| c.targets.standby_low_priority = v);
                }
            }
            ui::ID_CHK_REGISTRY => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_registry);
                    self.update_config(|c| c.targets.registry_cache = v);
                }
            }
            ui::ID_CHK_COMBINE => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_combine);
                    self.update_config(|c| c.targets.combine_memory = v);
                }
            }
            ui::ID_CHK_STANDBY_LIST => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_standby_list);
                    self.update_config(|c| c.targets.standby_list = v);
                }
            }
            ui::ID_CHK_MODIFIED => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_modified);
                    self.update_config(|c| c.targets.modified_page_list = v);
                }
            }
            ui::ID_CMB_TRAY_CLICK => {
                if code == CBN_SELCHANGE
                    && let Some(action) = self.ui.selected_tray_click_action()
                {
                    self.update_config(|c| c.general.tray_click_action = action);
                }
            }
            ui::ID_CHK_AUTOSTART => {
                if code == BN_CLICKED {
                    let want = ui::is_checked(self.ui.chk_autostart);
                    self.set_autostart(want);
                }
            }
            ui::ID_CHK_AUTO_UPDATE => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_auto_update);
                    self.update_config(|c| c.general.auto_check_updates = v);
                }
            }
            ui::ID_CHK_HOTKEY => {
                if code == BN_CLICKED {
                    let want = ui::is_checked(self.ui.chk_hotkey);
                    self.set_hotkey_enabled(want);
                }
            }
            ui::ID_CHK_NIGHT_ENABLED => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_night_enabled);
                    if self.update_config(|c| c.night_color.enabled = v) && !v {
                        self.shared.set_night_color_paused(false);
                        self.shared.restore_night_color();
                    }
                }
            }
            ui::ID_CHK_NIGHT_FULLSCREEN => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_night_fullscreen);
                    self.update_config(|c| c.night_color.pause_in_fullscreen = v);
                }
            }
            ui::ID_CHK_NIGHT_PAUSE_HOTKEY => {
                if code == BN_CLICKED {
                    let want = ui::is_checked(self.ui.chk_night_pause_hotkey);
                    self.set_night_pause_hotkey_enabled(want);
                }
            }
            ui::ID_CMB_NIGHT_KELVIN => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_night_kelvin()
                {
                    self.update_config(|c| c.night_color.night_kelvin = v);
                }
            }
            ui::ID_CMB_LATE_KELVIN => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_late_night_kelvin()
                {
                    self.update_config(|c| c.night_color.late_night_kelvin = v);
                }
            }
            ui::ID_CMB_NIGHT_START => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_night_start_minute()
                {
                    self.update_config(|c| c.night_color.start_minute = v);
                }
            }
            ui::ID_CMB_NIGHT_END => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_night_end_minute()
                {
                    self.update_config(|c| c.night_color.end_minute = v);
                }
            }
            ui::ID_CMB_NIGHT_TRANSITION => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_night_transition_minutes()
                {
                    self.update_config(|c| c.night_color.transition_minutes = v);
                }
            }
            ui::ID_CMB_NIGHT_MODE => {
                if code == CBN_SELCHANGE
                    && let Some(mode) = self.ui.selected_night_schedule_mode()
                {
                    self.update_config(|c| c.night_color.schedule_mode = mode);
                }
            }
            ui::ID_EDIT_NIGHT_LAT => {
                if code == EN_KILLFOCUS {
                    self.commit_night_latitude();
                }
            }
            ui::ID_EDIT_NIGHT_LON => {
                if code == EN_KILLFOCUS {
                    self.commit_night_longitude();
                }
            }
            ui::ID_CHK_KEEP_AWAKE => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_keep_awake);
                    self.set_keep_awake_enabled(v);
                }
            }
            ui::ID_CHK_KEEP_DISPLAY => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_keep_display);
                    if self.update_config(|c| c.keep_awake.keep_display_on = v) {
                        self.sync_keep_awake_from_config(false);
                    }
                }
            }
            ui::ID_CHK_KEEP_BATTERY => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_keep_battery);
                    if self.update_config(|c| c.keep_awake.disable_on_battery = v) {
                        self.sync_keep_awake_from_config(false);
                    }
                }
            }
            ui::ID_CMB_KEEP_DURATION => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_keep_awake_duration()
                    && self.update_config(|c| c.keep_awake.duration_minutes = v)
                {
                    self.sync_keep_awake_from_config(true);
                }
            }
            ui::ID_CHK_CLIPBOARD => {
                if code == BN_CLICKED {
                    let want = ui::is_checked(self.ui.chk_clipboard);
                    if self.update_config(|c| c.clipboard.enabled = want) {
                        if !want {
                            self.shared.set_clipboard_paused(false);
                        }
                        log::info(if want {
                            "클립보드 히스토리 사용"
                        } else {
                            "클립보드 히스토리 중지"
                        });
                    }
                    self.update_clipboard_status();
                }
            }
            ui::ID_CHK_CLIPBOARD_PAUSE => {
                if code == BN_CLICKED {
                    let want = ui::is_checked(self.ui.chk_clipboard_pause);
                    self.set_clipboard_paused(want);
                }
            }
            ui::ID_CHK_CLIPBOARD_HOTKEY => {
                if code == BN_CLICKED {
                    let want = ui::is_checked(self.ui.chk_clipboard_hotkey);
                    self.set_clipboard_hotkey_enabled(want);
                }
            }
            ui::ID_BTN_CLIPBOARD_OPEN => {
                if code == BN_CLICKED {
                    self.open_clipboard_window();
                }
            }
            ui::ID_CMB_CLIPBOARD_RETENTION => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_clipboard_retention()
                    && self.update_config(|c| c.clipboard.retention_days = v)
                {
                    self.prune_clipboard();
                }
            }
            ui::ID_CMB_CLIPBOARD_MAX => {
                if code == CBN_SELCHANGE
                    && let Some(v) = self.ui.selected_clipboard_max_items()
                    && self.update_config(|c| c.clipboard.max_items = v)
                {
                    self.prune_clipboard();
                }
            }
            ui::ID_BTN_UPDATE => {
                if code == BN_CLICKED {
                    let available = matches!(&self.update_state, UpdateState::Available(_));
                    if available {
                        self.confirm_install_update();
                    } else {
                        self.request_update_check_manual();
                    }
                }
            }
            ui::ID_BTN_HOTKEYS => {
                if code == BN_CLICKED {
                    self.open_hotkey_window();
                }
            }
            ui::ID_BTN_THEME => {
                if code == BN_CLICKED {
                    self.cycle_theme();
                }
            }
            ui::ID_BTN_CLIPBOARD_PROTECT => {
                if code == BN_CLICKED {
                    self.open_protect_window();
                }
            }
            ui::ID_BTN_DEFAULTS if code == BN_CLICKED => {
                self.restore_defaults();
            }
            _ => {}
        }
    }

    fn on_metrics(&mut self) {
        let numeric = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .numeric_tray;
        if !self.cleaning {
            self.tray.set_percent(numeric.then(|| {
                self.shared
                    .current_metrics()
                    .phys_pct()
                    .round()
                    .clamp(0., 100.) as u8
            }));
        }
        if self.ui.page == Page::Home {
            let d = self
                .shared
                .dashboard
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            ui::set_text(self.ui.pause_label, &d.status);
        }
        if self.ui.page == Page::Smart
            && unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.hwnd).as_bool()
            }
        {
            let snapshot = self
                .shared
                .dashboard
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            self.ui.advanced.update(&snapshot);
        }
        let metrics = self.shared.current_metrics();
        self.ui.update_metrics(&metrics);
        self.ui.invalidate_trend();
        if !self.cleaning {
            self.tray.set_tip(&tray::format_tooltip_with_pause(
                &metrics,
                self.shared.is_auto_paused(),
            ));
        }
        self.update_keep_awake_tick();
    }

    fn on_clean_start(&mut self, _manual: bool) {
        self.cleaning = true;
        self.ui.animation = None;
        self.ui.update_cleaning(true);
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_enabled(&cfg, true);
        self.tray.set_state(true, &tray::cleaning_tooltip());
    }

    fn on_clean_done(&mut self, manual: bool) {
        self.cleaning = false;
        let report = self
            .shared
            .last_report
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let is_manual = manual;
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.update_cleaning(false);
        self.ui.apply_enabled(&cfg, false);
        let metrics = self.shared.current_metrics();
        self.tray.set_state(
            false,
            &tray::format_tooltip_with_pause(&metrics, self.shared.is_auto_paused()),
        );

        if self.pending_exit {
            self.exit_app();
            return;
        }

        let history_snapshot = self
            .shared
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.refresh_history(&history_snapshot);

        if let Some(report) = report {
            let time = local_time_hms();
            let label = ui::format_last_report(is_manual, &time, &report);
            self.ui.set_last_report(&label);
            if report.any_success()
                && self.ui.page == Page::Home
                && unsafe {
                    windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(self.hwnd).as_bool()
                }
            {
                self.ui.animation = Some((Instant::now(), report.freed_bytes, label));
                unsafe {
                    SetTimer(Some(self.hwnd), 7813, 40, None);
                }
            }
            if is_manual {
                let text = ui::manual_clean_balloon_text(&report);
                self.balloon("DalbearCleaner", &text, NIIF_INFO);
            }
        }
    }

    fn on_timer(&mut self, id: usize) {
        if id == 7813 {
            if !self.ui.animate() {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), 7813);
                }
            }
            return;
        }
        if id == TIMER_INSTALLED_NOTIFY {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_INSTALLED_NOTIFY);
            }
            if let Some(old) = self.updated_from.clone() {
                let text = if old.is_empty() {
                    format!(
                        "DalbearCleaner v{}로 업데이트되었습니다.",
                        updater::current_version()
                    )
                } else {
                    format!(
                        "DalbearCleaner v{}로 업데이트되었습니다. (이전 v{})",
                        updater::current_version(),
                        old
                    )
                };
                self.balloon("업데이트 완료", &text, NIIF_INFO);
            }
        } else if id == TIMER_TRAY_RETRY {
            self.retry_tray_add();
        } else if id == TIMER_STARTUP_WARNING {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_STARTUP_WARNING);
            }
            if let Some(err) = self.startup_warning.take() {
                self.notify_config_save_failure(&err);
            }
        }
    }

    fn current_tray_tip_and_state(&self) -> (String, bool) {
        let cleaning = self.is_cleaning();
        let tip = if cleaning {
            tray::cleaning_tooltip()
        } else {
            tray::format_tooltip_with_pause(
                &self.shared.current_metrics(),
                self.shared.is_auto_paused(),
            )
        };
        (tip, cleaning)
    }

    fn schedule_tray_retry(&mut self) {
        self.tray_retry_count = 0;
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_TRAY_RETRY, 1000, None);
        }
    }

    fn retry_tray_add(&mut self) {
        if self.tray.is_added() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TRAY_RETRY);
            }
            return;
        }
        let (tip, cleaning) = self.current_tray_tip_and_state();
        if self.tray.add(WM_APP_TRAY, &tip) {
            if cleaning {
                self.tray.set_state(true, &tip);
            }
            self.tray_retry_count = 0;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TRAY_RETRY);
            }
            log::info("트레이 아이콘 등록 재시도 성공");
            return;
        }
        self.tray_retry_count = self.tray_retry_count.saturating_add(1);
        if self.tray_retry_count >= TRAY_RETRY_ATTEMPTS {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TRAY_RETRY);
            }
            log::error("트레이 아이콘 등록 재시도 한도를 초과했습니다");
        }
    }

    fn readd_tray(&mut self) {
        let (tip, cleaning) = self.current_tray_tip_and_state();
        if self.tray.readd(WM_APP_TRAY, &tip, cleaning) {
            self.tray_retry_count = 0;
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_TRAY_RETRY);
            }
            log::info("트레이 아이콘 재등록 완료");
        } else {
            log::warn("트레이 아이콘 재등록 실패, 재시도 예약");
            self.schedule_tray_retry();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_autostart_and_updated_arguments() {
        assert_eq!(
            AppArgs::parse(&["exe".into()]),
            AppArgs {
                autostart: false,
                updated_from: None
            }
        );
        assert_eq!(
            AppArgs::parse(&["exe".into(), "--autostart".into()]),
            AppArgs {
                autostart: true,
                updated_from: None
            }
        );
        assert_eq!(
            AppArgs::parse(&["exe".into(), "--updated".into(), "0.1.0".into()]),
            AppArgs {
                autostart: false,
                updated_from: Some("0.1.0".into())
            }
        );
        // Missing value after --updated is ignored.
        assert_eq!(
            AppArgs::parse(&["exe".into(), "--updated".into()]),
            AppArgs::default()
        );
        assert_eq!(
            AppArgs::parse(&[
                "exe".into(),
                "--noise".into(),
                "--updated".into(),
                "0.2.0".into(),
                "--autostart".into(),
            ]),
            AppArgs {
                autostart: true,
                updated_from: Some("0.2.0".into())
            }
        );
    }

    #[test]
    fn restored_defaults_keep_only_autostart_setting() {
        let cfg = restored_defaults(true);
        assert!(cfg.general.run_at_startup);
        assert_eq!(
            cfg.general.tray_click_action,
            crate::config::TrayClickAction::Clean
        );
        assert!(cfg.general.auto_check_updates);
        assert!(!cfg.general.hotkey_enabled);
        assert_eq!(cfg.night_color, crate::config::NightColorConfig::default());
        assert_eq!(cfg.keep_awake, crate::config::KeepAwakeConfig::default());
        assert_eq!(cfg.clipboard, crate::config::ClipboardConfig::default());
        assert_eq!(cfg.hotkeys, crate::config::HotkeysConfig::default());
        assert_eq!(cfg.auto_clean, crate::config::AutoCleanConfig::default());
        assert_eq!(cfg.targets, crate::config::TargetConfig::default());

        let cfg = restored_defaults(false);
        assert!(!cfg.general.run_at_startup);
    }

    #[test]
    fn tray_click_behavior_maps_action_and_targets() {
        use crate::config::TrayClickAction;
        assert_eq!(
            tray_click_behavior(TrayClickAction::Clean, true),
            TrayClickBehavior::Clean
        );
        assert_eq!(
            tray_click_behavior(TrayClickAction::Clean, false),
            TrayClickBehavior::ShowWindow
        );
        assert_eq!(
            tray_click_behavior(TrayClickAction::OpenWindow, true),
            TrayClickBehavior::ShowWindow
        );
        assert_eq!(
            tray_click_behavior(TrayClickAction::OpenWindow, false),
            TrayClickBehavior::ShowWindow
        );
        assert_eq!(
            tray_click_behavior(TrayClickAction::Nothing, true),
            TrayClickBehavior::Ignore
        );
    }
}
