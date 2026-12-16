//! Application state, engine thread, update orchestration and main window proc.

use crate::cleaner::{self, CleanKind, CleanReport};
use crate::config::{self, Config};
use crate::history::{self, CleanHistory, CleanRecord};
use crate::log;
use crate::memory::{Metrics, Sampler};
use crate::scheduler::{self, CleanAction, SchedulerState};
use crate::tray::{self, Tray};
use crate::ui::{self, Page, Ui};
use crate::updater::{self, AvailableUpdate, UpdateState};
use crate::util::{format_freed_phrase, local_datetime, local_time_hms, wide};
use semver::Version;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    FillRect, HBRUSH, HDC, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODT_BUTTON};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::{NIIF_ERROR, NIIF_INFO, NOTIFY_ICON_INFOTIP_FLAGS, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CBN_SELCHANGE, CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetClientRect, GetMessageW, GetWindowLongPtrW,
    IDC_ARROW, IDYES, IsDialogMessageW, KillTimer, LoadCursorW, LoadIconW, MB_ICONQUESTION,
    MB_YESNO, MSG, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SIZE_MINIMIZED, SW_HIDE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
    WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DPICHANGED, WM_DRAWITEM, WM_ENDSESSION, WM_ERASEBKGND, WM_NCCREATE,
    WM_NEXTDLGCTL, WM_QUERYENDSESSION, WM_SIZE, WM_TIMER, WNDCLASS_STYLES, WNDCLASSEXW,
};
use windows::core::{PCWSTR, w};

const WM_APP: u32 = 0x8000;
pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_METRICS: u32 = WM_APP + 2;
pub const WM_APP_CLEAN_START: u32 = WM_APP + 3;
pub const WM_APP_CLEAN_DONE: u32 = WM_APP + 4;
pub const WM_APP_UPDATE: u32 = WM_APP + 5;
pub const WM_APP_UPDATE_EXIT: u32 = WM_APP + 6;
pub const WM_APP_AUTOSTART_DONE: u32 = WM_APP + 7;
pub const WM_APP_HISTORY_CLEARED: u32 = WM_APP + 8;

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

pub fn restored_defaults(run_at_startup: bool) -> Config {
    let mut cfg = Config::default();
    cfg.general.run_at_startup = run_at_startup;
    cfg.normalize();
    cfg
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanRequest {
    pub kind: CleanKind,
    pub manual: bool,
}

/// Which kind of notification balloon was shown most recently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BalloonKind {
    #[default]
    Other,
    UpdateAvailable,
}

/// Only an update-availability balloon should open the install confirmation.
pub fn balloon_click_installs(kind: BalloonKind, state: &UpdateState) -> bool {
    kind == BalloonKind::UpdateAvailable && matches!(state, UpdateState::Available(_))
}

pub struct AutostartOutcome {
    pub want: bool,
    pub result: Result<(), String>,
}

pub struct Shared {
    pub config: Mutex<Config>,
    pub metrics: Mutex<Metrics>,
    pub last_report: Mutex<Option<CleanReport>>,
    pub update_state: Mutex<UpdateState>,
    pub history: Mutex<CleanHistory>,
    pub cleaning: AtomicBool,
    pub shutdown: AtomicBool,
    pub hwnd: AtomicIsize,
    pub update_check_requested: AtomicBool,
    pub update_busy: AtomicBool,
    pub autostart_busy: AtomicBool,
    pub auto_clean_paused: AtomicBool,
    history_clear_requested: AtomicBool,
    history_clear_busy: AtomicBool,
    history_clear_result: Mutex<Option<Result<CleanHistory, String>>>,
    autostart_outcome: Mutex<Option<AutostartOutcome>>,
    clean_request: Mutex<Option<CleanRequest>>,
    clean_cv: Condvar,
}

impl Shared {
    pub fn new(config: Config) -> Self {
        Self {
            config: Mutex::new(config),
            metrics: Mutex::new(Metrics::default()),
            last_report: Mutex::new(None),
            update_state: Mutex::new(UpdateState::Idle),
            history: Mutex::new(CleanHistory::default()),
            cleaning: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
            update_check_requested: AtomicBool::new(false),
            update_busy: AtomicBool::new(false),
            autostart_busy: AtomicBool::new(false),
            auto_clean_paused: AtomicBool::new(false),
            history_clear_requested: AtomicBool::new(false),
            history_clear_busy: AtomicBool::new(false),
            history_clear_result: Mutex::new(None),
            autostart_outcome: Mutex::new(None),
            clean_request: Mutex::new(None),
            clean_cv: Condvar::new(),
        }
    }

    /// Queue a manual full clean. Returns false when one is already queued/running.
    pub fn request_manual_clean(&self) -> bool {
        let mut pending = self.clean_request.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_some() || self.cleaning.load(Ordering::SeqCst) {
            return false;
        }
        *pending = Some(CleanRequest {
            kind: CleanKind::Full,
            manual: true,
        });
        self.clean_cv.notify_one();
        true
    }

    pub fn take_clean_request(&self) -> Option<CleanRequest> {
        let mut pending = self.clean_request.lock().unwrap_or_else(|e| e.into_inner());
        let request = pending.take()?;
        // Mark in-progress while still holding the mutex so `request_manual_clean`
        // cannot slip a second request between take and flag update.
        self.cleaning.store(true, Ordering::SeqCst);
        Some(request)
    }

    /// Wake the engine thread from its timed wait. Lock the condvar mutex so a
    /// notification cannot be lost between the engine's flag check and wait.
    pub fn wake(&self) {
        let _guard = self.clean_request.lock().unwrap_or_else(|e| e.into_inner());
        self.clean_cv.notify_all();
    }

    pub fn current_metrics(&self) -> Metrics {
        *self.metrics.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn hwnd(&self) -> Option<HWND> {
        let raw = self.hwnd.load(Ordering::SeqCst);
        if raw == 0 {
            None
        } else {
            Some(HWND(raw as *mut c_void))
        }
    }

    /// Append a clean record (newest first) and return the updated snapshot.
    pub fn record_clean(&self, record: CleanRecord) -> CleanHistory {
        let mut guard = self.history.lock().unwrap_or_else(|e| e.into_inner());
        guard.push(record);
        guard.clone()
    }

    /// Queue a manual update check. The engine thread alone claims `update_busy`.
    pub fn request_update_check(&self) -> bool {
        if self.update_busy.load(Ordering::SeqCst)
            || self.update_check_requested.load(Ordering::SeqCst)
        {
            return false;
        }
        self.update_check_requested.store(true, Ordering::SeqCst);
        self.wake();
        true
    }

    /// Claim exclusive ownership of update work (check/download/install).
    pub fn begin_update_work(&self) -> bool {
        self.update_busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Claim the single background autostart (`schtasks`) slot.
    pub fn begin_autostart_work(&self) -> bool {
        self.autostart_busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Store the worker outcome and notify the UI thread.
    pub fn complete_autostart_work(&self, outcome: AutostartOutcome) {
        *self
            .autostart_outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(outcome);
        post_to_ui(self, WM_APP_AUTOSTART_DONE, 0, 0);
    }

    pub fn take_autostart_outcome(&self) -> Option<AutostartOutcome> {
        self.autostart_outcome
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Toggle the session-only auto clean pause and return the new state.
    pub fn toggle_auto_pause(&self) -> bool {
        let was_paused = self.auto_clean_paused.fetch_xor(true, Ordering::SeqCst);
        !was_paused
    }

    pub fn is_auto_paused(&self) -> bool {
        self.auto_clean_paused.load(Ordering::SeqCst)
    }

    /// Queue a history clear for the engine thread (single history writer).
    pub fn begin_history_clear(&self) -> bool {
        if self.history_clear_busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.history_clear_requested.store(true, Ordering::SeqCst);
        self.wake();
        true
    }

    pub fn take_history_clear_request(&self) -> bool {
        self.history_clear_requested.swap(false, Ordering::SeqCst)
    }

    pub fn finish_history_clear(&self) -> Option<Result<CleanHistory, String>> {
        self.history_clear_busy.store(false, Ordering::SeqCst);
        self.history_clear_result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }
}

/// Clear history and persist the empty snapshot; roll back if persistence fails.
/// Must run on the engine thread (the only writer of history + history.json).
pub fn clear_history_with(
    shared: &Shared,
    persist: impl FnOnce(&CleanHistory) -> Result<(), String>,
) -> Result<CleanHistory, String> {
    let (previous, snapshot) = {
        let mut guard = shared.history.lock().unwrap_or_else(|e| e.into_inner());
        let previous = guard.clone();
        guard.clear();
        (previous, guard.clone())
    };
    match persist(&snapshot) {
        Ok(()) => Ok(snapshot),
        Err(err) => {
            *shared.history.lock().unwrap_or_else(|e| e.into_inner()) = previous;
            Err(err)
        }
    }
}

/// Atomically adopt `candidate` only when it was persisted successfully.
pub fn commit_config(
    shared: &Shared,
    candidate: &Config,
    saved: Result<(), String>,
) -> Result<(), String> {
    match saved {
        Ok(()) => {
            *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = candidate.clone();
            Ok(())
        }
        Err(err) => Err(err),
    }
}

pub struct SingleInstance(HANDLE);

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub enum InstanceLock {
    First(SingleInstance),
    AlreadyRunning,
    Unavailable,
}

/// Try to create a named mutex, optionally retrying while another instance exits.
pub fn acquire_named_mutex(name: &str, attempts: u32, delay: Duration) -> InstanceLock {
    let name_w = wide(name);
    let attempts = attempts.max(1);
    for attempt in 0..attempts {
        match unsafe { CreateMutexW(None, false, PCWSTR(name_w.as_ptr())) } {
            Ok(handle) => {
                let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
                if already_exists {
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                    if attempt + 1 < attempts {
                        thread::sleep(delay);
                        continue;
                    }
                    return InstanceLock::AlreadyRunning;
                }
                return InstanceLock::First(SingleInstance(handle));
            }
            Err(_) => return InstanceLock::Unavailable,
        }
    }
    InstanceLock::AlreadyRunning
}

/// Acquire the single-instance mutex. A self-update restart (`--updated`) waits
/// up to ~10 seconds for the old process to finish exiting.
pub fn acquire_instance_lock(wait_for_previous: bool) -> InstanceLock {
    const INSTANCE_MUTEX_NAME: &str = "Local\\DalbearCleanerSingleInstance";
    if wait_for_previous {
        acquire_named_mutex(INSTANCE_MUTEX_NAME, 100, Duration::from_millis(100))
    } else {
        acquire_named_mutex(INSTANCE_MUTEX_NAME, 1, Duration::from_millis(0))
    }
}

/// Tracks which update version was already announced via balloon so repeated
/// checks do not spam, while allowing a new balloon after an install failure.
#[derive(Default)]
pub struct UpdateNotice {
    notified: Option<Version>,
}

impl UpdateNotice {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true when `state` is an available update that has not been
    /// announced yet, and records it as announced.
    pub fn should_announce(&mut self, state: &UpdateState) -> bool {
        match state {
            UpdateState::Available(update) => {
                if self.notified.as_ref() == Some(&update.version) {
                    false
                } else {
                    self.notified = Some(update.version.clone());
                    true
                }
            }
            _ => false,
        }
    }

    /// Forget the announced version so retrying the same version balloons again.
    pub fn on_install_failure(&mut self) {
        self.notified = None;
    }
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
}

impl App {
    fn new(
        config: Config,
        args: AppArgs,
        startup_warning: Option<String>,
        history: CleanHistory,
    ) -> Self {
        let shared = Arc::new(Shared::new(config));
        *shared.history.lock().unwrap_or_else(|e| e.into_inner()) = history;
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
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_config(&cfg);
        self.ui.update_update_state(&UpdateState::Idle);
        self.ui.set_tray_hint(cfg.general.clean_on_tray_click);

        let dpi = ui::get_dpi(self.hwnd);
        ui::layout(&mut self.ui, dpi);
        ui::resize_main_window(self.hwnd, dpi);
        self.ui.set_page(Page::Home);
        self.ui.update_cleaning(false);
        self.ui.apply_enabled(&cfg, false);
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
        if cfg.general.clean_on_tray_click && cfg.targets.any_enabled() {
            self.request_clean();
        } else {
            self.show_window();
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

    pub fn request_update_check_manual(&mut self) {
        // The engine thread claims `update_busy` and reports `Checking` once it
        // actually starts the worker, so there is no busy-flag deadlock.
        let _ = self.shared.request_update_check();
    }

    pub fn confirm_install_update(&mut self) {
        let UpdateState::Available(update) = self.update_state.clone() else {
            return;
        };
        if self.shared.update_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let text = format!(
            "DalbearCleaner v{} 버전으로 업데이트하시겠습니까?\n\n다운로드하고 확인한 뒤 프로그램을 다시 시작합니다.",
            update.version
        );
        if !confirm(self.hwnd, &text, "DalbearCleaner 업데이트") {
            self.shared.update_busy.store(false, Ordering::SeqCst);
            return;
        }
        self.set_update_state(UpdateState::Downloading {
            version: update.version.clone(),
        });
        spawn_install_update(self.shared.clone(), update);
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

    fn update_available_balloon(&mut self, version: &Version) {
        let text = format!("새 버전 v{version}을(를) 사용할 수 있습니다. 클릭하여 설치하세요.");
        self.last_balloon = BalloonKind::UpdateAvailable;
        self.tray
            .balloon("DalbearCleaner 업데이트", &text, NIIF_INFO);
    }

    fn set_update_state(&mut self, state: UpdateState) {
        *self
            .shared
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = state.clone();
        self.update_state = state.clone();
        self.ui.update_update_state(&state);
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_enabled(&cfg, self.cleaning);
    }

    fn update_config(&mut self, change: impl FnOnce(&mut Config)) {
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
            self.ui.set_tray_hint(previous.general.clean_on_tray_click);
            return;
        }
        self.ui.apply_enabled(&candidate, self.cleaning);
        self.ui.set_tray_hint(candidate.general.clean_on_tray_click);
    }

    fn restore_defaults(&mut self) {
        let text = "자동 정리, 정리 항목, 일반 설정을 기본값으로 되돌리시겠습니까?\nWindows 시작 시 실행 설정은 유지됩니다.";
        if !confirm(self.hwnd, text, "기본값으로") {
            return;
        }
        let candidate = {
            let guard = self.shared.config.lock().unwrap_or_else(|e| e.into_inner());
            restored_defaults(guard.general.run_at_startup)
        };
        let saved = config::save(&candidate);
        if let Err(err) = commit_config(&self.shared, &candidate, saved) {
            self.notify_config_save_failure(&err);
            return;
        }
        self.ui.apply_config(&candidate);
        self.ui.apply_enabled(&candidate, self.cleaning);
        self.ui.set_tray_hint(candidate.general.clean_on_tray_click);
    }

    fn notify_config_save_failure(&mut self, err: &str) {
        log::error(&format!("설정 저장 실패: {err}"));
        let text = format!("설정을 저장하지 못했습니다.\n{err}");
        self.balloon("설정 저장 실패", &text, NIIF_ERROR);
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

    fn on_command(&mut self, wparam: WPARAM, _lparam: LPARAM) {
        let id = wparam.0 & 0xFFFF;
        let code = ((wparam.0 >> 16) & 0xFFFF) as u32;

        match id {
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
            ui::ID_CHK_TRAY_CLICK => {
                if code == BN_CLICKED {
                    let v = ui::is_checked(self.ui.chk_tray_click);
                    self.update_config(|c| c.general.clean_on_tray_click = v);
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
            ui::ID_BTN_DEFAULTS if code == BN_CLICKED => {
                self.restore_defaults();
            }
            _ => {}
        }
    }

    fn on_metrics(&mut self) {
        let metrics = self.shared.current_metrics();
        self.ui.update_metrics(&metrics);
        if !self.cleaning {
            self.tray.set_tip(&tray::format_tooltip_with_pause(
                &metrics,
                self.shared.is_auto_paused(),
            ));
        }
    }

    fn on_clean_start(&mut self, _manual: bool) {
        self.cleaning = true;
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
            if is_manual {
                let text = ui::manual_clean_balloon_text(&report);
                self.balloon("DalbearCleaner", &text, NIIF_INFO);
            }
        }
    }

    fn on_update_message(&mut self, kind: u32) {
        let state = self
            .shared
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.update_state = state.clone();
        self.ui.update_update_state(&state);
        let cfg = self
            .shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        self.ui.apply_enabled(&cfg, self.cleaning);

        match kind {
            1 => {
                if let UpdateState::Available(update) = &state
                    && self.update_notice.should_announce(&state)
                {
                    let version = update.version.clone();
                    self.update_available_balloon(&version);
                }
            }
            2 => {
                if let UpdateState::Failed { message } = &state {
                    self.update_notice.on_install_failure();
                    let message = message.clone();
                    self.balloon("업데이트 실패", &message, NIIF_ERROR);
                }
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, id: usize) {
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

fn confirm(hwnd: HWND, text: &str, title: &str) -> bool {
    let text_w = wide(text);
    let title_w = wide(title);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(text_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

fn post_to_ui(shared: &Shared, msg: u32, wparam: usize, lparam: isize) {
    if let Some(hwnd) = shared.hwnd() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam));
        }
    }
}

fn spawn_engine(shared: Arc<Shared>) {
    if let Err(err) = thread::Builder::new()
        .name("dalbear-engine".into())
        .spawn(move || engine_loop(shared))
    {
        log::error(&format!("정리 엔진 스레드 시작 실패: {err}"));
    }
}

fn engine_loop(shared: Arc<Shared>) {
    let start = Instant::now();
    let mut sampler = Sampler::new();
    let _ = sampler.sample(); // prime PDH counters
    let mut sched = SchedulerState::new(0);
    let mut next_tick = Instant::now();
    let mut last_auto_check: Option<u64> = None;

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }

        if let Some(req) = shared.take_clean_request() {
            run_clean(&shared, &mut sched, &start, req.kind, req.manual);
            next_tick = Instant::now();
            continue;
        }

        if shared.update_check_requested.swap(false, Ordering::SeqCst) && shared.begin_update_work()
        {
            spawn_update_check(shared.clone(), true);
        }

        if shared.take_history_clear_request() {
            let result = clear_history_with(&shared, history::save);
            if let Err(err) = &result {
                log::error(&format!("정리 기록 저장 실패: {err}"));
            }
            *shared
                .history_clear_result
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(result);
            post_to_ui(&shared, WM_APP_HISTORY_CLEARED, 0, 0);
        }

        if Instant::now() >= next_tick {
            next_tick = Instant::now() + Duration::from_secs(1);
            let metrics = sampler.sample();
            *shared.metrics.lock().unwrap_or_else(|e| e.into_inner()) = metrics;
            post_to_ui(&shared, WM_APP_METRICS, 0, 0);

            let cfg = shared
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let now_secs = start.elapsed().as_secs();

            let auto_relevant = cfg.auto_clean.physical_percent_enabled
                || cfg.auto_clean.pagefile_percent_enabled
                || cfg.auto_clean.working_set_percent_enabled
                || cfg.auto_clean.interval_enabled
                || cfg.auto_clean.cache_purge_enabled;
            if !shared.is_auto_paused() && auto_relevant {
                let fullscreen =
                    cfg.auto_clean.skip_fullscreen && scheduler::is_fullscreen_foreground();
                let action = scheduler::evaluate(
                    &cfg.auto_clean,
                    &metrics,
                    now_secs,
                    &sched,
                    fullscreen,
                    cfg.targets.any_enabled(),
                );
                let run = match action {
                    CleanAction::Full => Some((CleanKind::Full, false)),
                    CleanAction::CachePurge => Some((CleanKind::CachePurge, false)),
                    CleanAction::None => None,
                };
                if let Some((kind, manual)) = run {
                    run_clean(&shared, &mut sched, &start, kind, manual);
                    next_tick = Instant::now();
                    continue;
                }
            }

            if cfg.general.auto_check_updates {
                let due = match last_auto_check {
                    None => now_secs >= 3,
                    Some(t) => now_secs.saturating_sub(t) >= updater::UPDATE_RECHECK_SECS,
                };
                if due && shared.begin_update_work() {
                    last_auto_check = Some(now_secs);
                    spawn_update_check(shared.clone(), false);
                }
            }
        }

        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }

        let pending = shared
            .clean_request
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if pending.is_some() || shared.update_check_requested.load(Ordering::SeqCst) {
            drop(pending);
            continue;
        }
        let wait = next_tick.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            drop(pending);
            continue;
        }
        let guard = match shared.clean_cv.wait_timeout(pending, wait) {
            Ok((guard, _)) => guard,
            Err(err) => err.into_inner().0,
        };
        drop(guard);
    }
}

fn run_clean(
    shared: &Shared,
    sched: &mut SchedulerState,
    start: &Instant,
    kind: CleanKind,
    manual: bool,
) {
    {
        let _guard = shared
            .clean_request
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        shared.cleaning.store(true, Ordering::SeqCst);
    }
    let targets = shared
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .targets
        .clone();
    post_to_ui(shared, WM_APP_CLEAN_START, usize::from(manual), 0);

    let report = match kind {
        CleanKind::Full => cleaner::run_full(&targets),
        CleanKind::CachePurge => cleaner::run_cache_purge(),
    };

    let now = start.elapsed().as_secs();
    match kind {
        CleanKind::Full => {
            if manual {
                sched.on_manual_clean(now);
            } else {
                sched.on_full_clean(now);
            }
        }
        CleanKind::CachePurge => sched.on_cache_purge(now),
    }

    let kind_label = match kind {
        CleanKind::Full => "전체",
        CleanKind::CachePurge => "스탠바이 캐시",
    };
    let mode = if manual { "수동" } else { "자동" };
    log::info(&format!(
        "{mode} 정리({kind_label}) 완료: {}, {}ms, 성공 [{}], 실패 [{}]",
        format_freed_phrase(report.freed_bytes),
        report.duration_ms,
        report.succeeded.join(", "),
        report.failed.join(", ")
    ));

    let record = history::record_from_report(&report, manual, local_datetime());
    let snapshot = shared.record_clean(record);
    if let Err(err) = history::save(&snapshot) {
        log::warn(&format!("정리 기록 저장 실패: {err}"));
    }

    *shared.last_report.lock().unwrap_or_else(|e| e.into_inner()) = Some(report);
    {
        let _guard = shared
            .clean_request
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        shared.cleaning.store(false, Ordering::SeqCst);
    }
    post_to_ui(shared, WM_APP_CLEAN_DONE, usize::from(manual), 0);
}

fn spawn_update_check(shared: Arc<Shared>, manual: bool) {
    let worker_shared = shared.clone();
    let spawned = thread::Builder::new()
        .name("dalbear-update-check".into())
        .spawn(move || update_check_worker(worker_shared, manual));
    if spawned.is_err() {
        log::error("업데이트 확인 스레드 시작 실패");
        if manual {
            *shared
                .update_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = UpdateState::Failed {
                message: "업데이트 확인 스레드를 시작하지 못했습니다".into(),
            };
            post_to_ui(&shared, WM_APP_UPDATE, 0, 0);
        }
        shared.update_busy.store(false, Ordering::SeqCst);
    }
}

fn update_check_worker(shared: Arc<Shared>, manual: bool) {
    if manual {
        *shared
            .update_state
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = UpdateState::Checking;
        post_to_ui(&shared, WM_APP_UPDATE, 0, 0);
    }
    let current = updater::current_version();
    match updater::check_for_update(&current) {
        Ok(Some(update)) => {
            *shared
                .update_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = UpdateState::Available(update);
            post_to_ui(&shared, WM_APP_UPDATE, 1, 0);
        }
        Ok(None) => {
            {
                let mut state = shared
                    .update_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if manual || !matches!(*state, UpdateState::Available(_)) {
                    *state = UpdateState::UpToDate { version: current };
                }
            }
            post_to_ui(&shared, WM_APP_UPDATE, 0, 0);
        }
        Err(err) => {
            log::warn(&format!("업데이트 확인 실패: {err}"));
            if manual {
                *shared
                    .update_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = UpdateState::Failed { message: err };
                post_to_ui(&shared, WM_APP_UPDATE, 0, 0);
            }
        }
    }
    shared.update_busy.store(false, Ordering::SeqCst);
}

fn spawn_install_update(shared: Arc<Shared>, update: AvailableUpdate) {
    let worker_shared = shared.clone();
    let spawned = thread::Builder::new()
        .name("dalbear-update-install".into())
        .spawn(move || install_update_worker(worker_shared, update));
    if spawned.is_err() {
        log::error("업데이트 설치 스레드 시작 실패");
        fail_install(&shared, "업데이트 설치 스레드를 시작하지 못했습니다".into());
    }
}

fn install_update_worker(shared: Arc<Shared>, update: AvailableUpdate) {
    let prepared = match updater::download_and_verify(&update, &updater::update_dir()) {
        Ok(path) => path,
        Err(err) => {
            log::error(&format!("업데이트 다운로드 실패: {err}"));
            fail_install(&shared, err);
            return;
        }
    };

    *shared
        .update_state
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = UpdateState::Installing {
        version: update.version.clone(),
    };
    post_to_ui(&shared, WM_APP_UPDATE, 0, 0);

    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            fail_install(&shared, format!("실행 파일 경로를 찾을 수 없습니다: {err}"));
            return;
        }
    };
    match updater::apply_update(&prepared, &exe, env!("CARGO_PKG_VERSION")) {
        Ok(()) => {
            log::info("업데이트 적용 완료, 새 버전 시작");
            post_to_ui(&shared, WM_APP_UPDATE_EXIT, 0, 0);
        }
        Err(err) => {
            log::error(&format!("업데이트 적용 실패: {err}"));
            fail_install(&shared, err);
        }
    }
}

fn fail_install(shared: &Shared, message: String) {
    *shared
        .update_state
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = UpdateState::Failed { message };
    shared.update_busy.store(false, Ordering::SeqCst);
    post_to_ui(shared, WM_APP_UPDATE, 2, 0);
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let app_ptr = (*cs).lpCreateParams as *mut App;
                if !app_ptr.is_null() {
                    let app = &mut *app_ptr;
                    app.hwnd = hwnd;
                    app.shared.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let app_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
        if app_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let app = &mut *app_ptr;

        match msg {
            WM_CREATE => app.on_create(),
            WM_COMMAND => {
                app.on_command(wparam, lparam);
                LRESULT(0)
            }
            WM_SIZE => {
                if (wparam.0 as u32) & 0xFFFF == SIZE_MINIMIZED {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_DESTROY => {
                app.shared.shutdown.store(true, Ordering::SeqCst);
                app.shared.wake();
                app.tray.remove();
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_TIMER => {
                app.on_timer(wparam.0);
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
                ui::layout(&mut app.ui, dpi);
                LRESULT(0)
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut c_void);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                FillRect(hdc, &rc, app.ui.bg_brush);
                LRESULT(1)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetBkMode(hdc, TRANSPARENT);
                SetBkColor(hdc, ui::COLOR_BG);
                SetTextColor(hdc, ui::COLOR_TEXT);
                LRESULT(app.ui.bg_brush.0 as isize)
            }
            WM_DRAWITEM => {
                let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                if dis.CtlType == ODT_BUTTON {
                    ui::draw_nav_item(&app.ui, dis);
                }
                LRESULT(1)
            }
            WM_NEXTDLGCTL => {
                // Dialog navigation (Tab/Shift+Tab) from IsDialogMessageW.
                // lParam != 0: wParam is the target HWND; lParam == 0:
                // wParam == 0 -> next tabstop, otherwise previous.
                if lparam.0 != 0 {
                    let target = HWND(wparam.0 as *mut c_void);
                    if !target.0.is_null() {
                        let _ = SetFocus(Some(target));
                    }
                } else {
                    let forward = wparam.0 == 0;
                    let _ = ui::focus_next_control(hwnd, forward);
                }
                LRESULT(0)
            }
            WM_APP_TRAY => {
                let raw = lparam.0 as usize;
                let event = (raw & 0xFFFF) as u32;
                let icon_id = ((raw >> 16) & 0xFFFF) as u32;
                if icon_id == tray::TRAY_ICON_ID {
                    let x = (wparam.0 & 0xFFFF) as u16 as i16 as i32;
                    let y = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
                    tray::handle_tray_event(app, event, x, y);
                }
                LRESULT(0)
            }
            WM_APP_METRICS => {
                app.on_metrics();
                LRESULT(0)
            }
            WM_APP_CLEAN_START => {
                app.on_clean_start((wparam.0 & 1) != 0);
                LRESULT(0)
            }
            WM_APP_CLEAN_DONE => {
                app.on_clean_done((wparam.0 & 1) != 0);
                LRESULT(0)
            }
            WM_APP_UPDATE => {
                app.on_update_message(wparam.0 as u32);
                LRESULT(0)
            }
            WM_APP_UPDATE_EXIT => {
                app.exit_app();
                LRESULT(0)
            }
            WM_APP_AUTOSTART_DONE => {
                app.on_autostart_done();
                LRESULT(0)
            }
            WM_APP_HISTORY_CLEARED => {
                app.on_history_cleared();
                LRESULT(0)
            }
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                if wparam.0 != 0 {
                    app.shared.shutdown.store(true, Ordering::SeqCst);
                    app.tray.remove();
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => {
                if app.show_request_msg != 0 && msg == app.show_request_msg {
                    app.show_window();
                    LRESULT(0)
                } else if app.taskbar_created_msg != 0 && msg == app.taskbar_created_msg {
                    app.readd_tray();
                    LRESULT(0)
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
        }
    }
}

pub fn run(config: Config, args: AppArgs, startup_warning: Option<String>) -> i32 {
    let hinst = unsafe {
        GetModuleHandleW(None)
            .map(|m| HINSTANCE(m.0))
            .unwrap_or_default()
    };
    ui::register_classes(hinst);

    let class_name = w!("DalbearCleanerMainWindow");
    let icon = unsafe {
        LoadIconW(Some(hinst), PCWSTR(std::ptr::without_provenance::<u16>(1))).unwrap_or_default()
    };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(main_wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: icon,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hbrBackground: HBRUSH::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: class_name,
        hIconSm: icon,
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        log::error("메인 창 클래스 등록 실패");
        return 1;
    }

    let app = Box::new(App::new(config, args, startup_warning, history::load()));
    let app_ptr = Box::into_raw(app);

    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("DalbearCleaner"),
            ui::main_window_style(),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            640,
            720,
            None,
            None,
            Some(hinst),
            Some(app_ptr as *const c_void),
        )
    };
    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(err) => {
            log::error(&format!("메인 창 생성 실패: {err}"));
            unsafe {
                drop(Box::from_raw(app_ptr));
            }
            return 1;
        }
    };

    let mut msg = MSG::default();
    let code = loop {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if ret.0 == 0 {
            break msg.wParam.0 as i32;
        }
        if ret.0 == -1 {
            break 1;
        }
        // Tab/Shift+Tab and arrow-key navigation between child controls.
        if unsafe { IsDialogMessageW(hwnd, &msg) }.as_bool() {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };

    unsafe {
        drop(Box::from_raw(app_ptr));
    }
    code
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
        assert!(cfg.general.clean_on_tray_click);
        assert!(cfg.general.auto_check_updates);
        assert_eq!(cfg.auto_clean, crate::config::AutoCleanConfig::default());
        assert_eq!(cfg.targets, crate::config::TargetConfig::default());

        let cfg = restored_defaults(false);
        assert!(!cfg.general.run_at_startup);
    }

    #[test]
    fn manual_update_check_request_is_consumed_only_after_engine_claims_busy() {
        let shared = Shared::new(Config::default());
        assert!(shared.request_update_check());
        assert!(!shared.request_update_check());
        assert!(shared.update_check_requested.swap(false, Ordering::SeqCst));
        assert!(shared.begin_update_work());
        assert!(shared.update_busy.load(Ordering::SeqCst));
        assert!(!shared.request_update_check());
        shared.update_busy.store(false, Ordering::SeqCst);
        assert!(shared.request_update_check());
    }

    #[test]
    fn updated_instance_lock_retries_then_succeeds_after_release() {
        let name = format!("Local\\DalbearCleanerTest-{}", std::process::id());
        let InstanceLock::First(first) = acquire_named_mutex(&name, 1, Duration::from_millis(5))
        else {
            panic!("first lock expected");
        };
        assert!(matches!(
            acquire_named_mutex(&name, 3, Duration::from_millis(10)),
            InstanceLock::AlreadyRunning
        ));
        drop(first);
        assert!(matches!(
            acquire_named_mutex(&name, 1, Duration::from_millis(5)),
            InstanceLock::First(_)
        ));
    }

    fn available_update(version: &str) -> UpdateState {
        UpdateState::Available(AvailableUpdate {
            version: Version::parse(version).unwrap(),
            tag: format!("v{version}"),
            exe_url: "https://example.com/DalbearCleaner.exe".into(),
            sha256_url: "https://example.com/DalbearCleaner.exe.sha256".into(),
            exe_size: 10,
            notes: String::new(),
            html_url: String::new(),
        })
    }

    #[test]
    fn history_clear_request_is_single_flight_and_result_is_taken_once() {
        let shared = Shared::new(Config::default());
        assert!(shared.begin_history_clear());
        assert!(!shared.begin_history_clear());
        assert!(shared.take_history_clear_request());
        assert!(!shared.take_history_clear_request());
        *shared.history_clear_result.lock().unwrap() = Some(Ok(CleanHistory::default()));
        let result = shared.finish_history_clear().expect("result");
        assert!(result.is_ok());
        assert!(shared.finish_history_clear().is_none());
        assert!(shared.begin_history_clear());
    }

    #[test]
    fn clear_history_with_rolls_back_on_save_failure() {
        let shared = Shared::new(Config::default());
        shared.record_clean(CleanRecord {
            time: "2026-12-17 10:00".into(),
            manual: true,
            kind: history::RecordKind::Full,
            freed_bytes: 128,
            duration_ms: 1,
            succeeded: vec!["워킹 셋".into()],
            failed: vec![],
        });
        assert_eq!(
            clear_history_with(&shared, |_| Err("디스크 가득 참".into())),
            Err("디스크 가득 참".into())
        );
        assert_eq!(shared.history.lock().unwrap().records.len(), 1);

        let snapshot = clear_history_with(&shared, |saved| {
            assert!(saved.records.is_empty());
            Ok(())
        })
        .expect("cleared");
        assert!(snapshot.records.is_empty());
        assert!(shared.history.lock().unwrap().records.is_empty());
    }

    #[test]
    fn auto_pause_toggle_returns_new_state() {
        let shared = Shared::new(Config::default());
        assert!(!shared.is_auto_paused());
        assert!(shared.toggle_auto_pause());
        assert!(shared.is_auto_paused());
        assert!(!shared.toggle_auto_pause());
        assert!(!shared.is_auto_paused());
    }

    #[test]
    fn record_clean_prepends_records_and_returns_snapshot() {
        let shared = Shared::new(Config::default());
        let first = CleanRecord {
            time: "2026-12-17 10:00".into(),
            manual: false,
            kind: history::RecordKind::Full,
            freed_bytes: 100,
            duration_ms: 1,
            succeeded: vec!["워킹 셋".into()],
            failed: vec![],
        };
        let second = CleanRecord {
            time: "2026-12-17 10:05".into(),
            ..first.clone()
        };
        assert_eq!(
            shared.record_clean(first.clone()).records,
            vec![first.clone()]
        );
        let snapshot = shared.record_clean(second.clone());
        assert_eq!(snapshot.records, vec![second, first]);
        assert_eq!(*shared.history.lock().unwrap(), snapshot);
    }

    #[test]
    fn balloon_click_opens_install_only_for_update_balloon() {
        let available = available_update("0.2.0");
        assert!(!balloon_click_installs(BalloonKind::Other, &available));
        assert!(!balloon_click_installs(
            BalloonKind::UpdateAvailable,
            &UpdateState::Idle
        ));
        assert!(!balloon_click_installs(
            BalloonKind::UpdateAvailable,
            &UpdateState::Failed {
                message: "x".into()
            }
        ));
        assert!(balloon_click_installs(
            BalloonKind::UpdateAvailable,
            &available
        ));
    }

    #[test]
    fn take_clean_request_marks_cleaning_atomically() {
        let shared = Shared::new(Config::default());
        assert!(shared.request_manual_clean());
        let req = shared.take_clean_request().expect("queued request");
        assert!(req.manual);
        assert_eq!(req.kind, CleanKind::Full);
        assert!(shared.cleaning.load(Ordering::SeqCst));
        assert!(!shared.request_manual_clean());
        shared.cleaning.store(false, Ordering::SeqCst);
        assert!(shared.request_manual_clean());
    }

    #[test]
    fn wake_blocks_on_clean_request_mutex_before_notifying() {
        let shared = Arc::new(Shared::new(Config::default()));
        let guard = shared.clean_request.lock().unwrap();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let waker = {
            let shared = shared.clone();
            thread::spawn(move || {
                let _ = started_tx.send(());
                shared.wake();
            })
        };
        started_rx.recv().unwrap();
        thread::sleep(Duration::from_millis(100));
        let finished_while_locked = waker.is_finished();
        drop(guard);
        waker.join().unwrap();
        assert!(
            !finished_while_locked,
            "wake must wait for the condvar mutex"
        );
    }

    #[test]
    fn autostart_background_work_is_single_flight_and_delivers_outcome_once() {
        let shared = Shared::new(Config::default());
        assert!(shared.begin_autostart_work());
        assert!(!shared.begin_autostart_work());

        shared.complete_autostart_work(AutostartOutcome {
            want: true,
            result: Ok(()),
        });
        let outcome = shared.take_autostart_outcome().expect("outcome queued");
        assert!(outcome.want);
        assert!(outcome.result.is_ok());
        assert!(shared.take_autostart_outcome().is_none());
        // The UI keeps the slot until it processes the outcome message.
        assert!(shared.autostart_busy.load(Ordering::SeqCst));
        shared.autostart_busy.store(false, Ordering::SeqCst);
        assert!(shared.begin_autostart_work());
    }

    #[test]
    fn config_commit_keeps_previous_values_when_save_fails() {
        let shared = Shared::new(Config::default());
        let previous = Config::default();
        let mut candidate = previous.clone();
        candidate.auto_clean.interval_enabled = true;
        candidate.auto_clean.interval_minutes = 60;
        candidate.general.clean_on_tray_click = false;

        let result = commit_config(&shared, &candidate, Err("디스크 가득 참".into()));
        assert_eq!(result, Err("디스크 가득 참".into()));
        assert_eq!(*shared.config.lock().unwrap(), previous);

        let result = commit_config(&shared, &candidate, Ok(()));
        assert_eq!(result, Ok(()));
        assert_eq!(*shared.config.lock().unwrap(), candidate);
    }

    #[test]
    fn update_notice_announces_once_and_again_after_install_failure() {
        let mut notice = UpdateNotice::new();
        let state = available_update("0.2.0");
        assert!(notice.should_announce(&state));
        assert!(!notice.should_announce(&state));
        notice.on_install_failure();
        assert!(notice.should_announce(&state));
        assert!(notice.should_announce(&available_update("0.3.0")));
        assert!(!notice.should_announce(&UpdateState::UpToDate {
            version: Version::parse("0.1.0").unwrap()
        }));
        assert!(!notice.should_announce(&UpdateState::Failed {
            message: "boom".into()
        }));
    }

    #[test]
    fn manual_clean_request_is_deduplicated_by_pending_and_cleaning_flags() {
        let shared = Shared::new(Config::default());
        assert!(shared.request_manual_clean());
        assert!(!shared.request_manual_clean());
        let req = shared.take_clean_request().expect("request queued");
        assert_eq!(
            req,
            CleanRequest {
                kind: CleanKind::Full,
                manual: true
            }
        );
        assert!(shared.take_clean_request().is_none());
        // Taking a request marks the clean as in progress until it finishes.
        assert!(shared.cleaning.load(Ordering::SeqCst));
        assert!(!shared.request_manual_clean());
        shared.cleaning.store(false, Ordering::SeqCst);
        assert!(shared.request_manual_clean());

        let shared = Shared::new(Config::default());
        shared.cleaning.store(true, Ordering::SeqCst);
        assert!(!shared.request_manual_clean());
    }
}
