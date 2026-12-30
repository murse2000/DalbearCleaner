//! Shared application state, single-instance lock and configuration/history commits.

use super::WM_APP_AUTOSTART_DONE;
use crate::cleaner::{CleanKind, CleanReport};
use crate::clipboard_history::ClipboardHistory;
use crate::config::Config;
use crate::history::{CleanHistory, CleanRecord};
use crate::memory::Metrics;
use crate::save_worker::SaveWorker;
use crate::trend::Trend;
use crate::updater::UpdateState;
use crate::util::wide;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CleanRequest {
    pub kind: CleanKind,
    pub manual: bool,
}

pub struct AutostartOutcome {
    pub want: bool,
    pub result: Result<(), String>,
}

pub struct Shared {
    pub dashboard: Mutex<crate::smart::Dashboard>,
    pub preview: Mutex<Option<(String, i32, std::time::Instant)>>,
    pub config: Mutex<Config>,
    pub metrics: Mutex<Metrics>,
    pub last_report: Mutex<Option<CleanReport>>,
    pub update_state: Mutex<UpdateState>,
    pub history: Mutex<CleanHistory>,
    pub clipboard_history: Mutex<ClipboardHistory>,
    pub trend: Mutex<Trend>,
    pub night_color: Mutex<crate::night_color::GammaController>,
    pub cleaning: AtomicBool,
    pub shutdown: AtomicBool,
    pub hwnd: AtomicIsize,
    pub update_check_requested: AtomicBool,
    pub update_busy: AtomicBool,
    pub autostart_busy: AtomicBool,
    pub auto_clean_paused: AtomicBool,
    pub clipboard_paused: AtomicBool,
    pub night_color_paused: AtomicBool,
    /// Set when resume/unlock/display events ask the engine to re-apply gamma.
    night_color_refresh: AtomicBool,
    /// Clipboard sequence number written by this app; matching updates are ignored.
    pub clipboard_ignore_seq: AtomicU32,
    /// Debounced background writer for `clipboard.bin`.
    clipboard_saver: Mutex<Option<SaveWorker<ClipboardHistory>>>,
    pub clipboard_save_error: Mutex<Option<String>>,
    history_clear_requested: AtomicBool,
    history_clear_busy: AtomicBool,
    pub(super) history_clear_result: Mutex<Option<Result<CleanHistory, String>>>,
    autostart_outcome: Mutex<Option<AutostartOutcome>>,
    pub(super) clean_request: Mutex<Option<CleanRequest>>,
    pub(super) clean_cv: Condvar,
}

impl Shared {
    pub fn new(config: Config) -> Self {
        Self {
            config: Mutex::new(config),
            dashboard: Mutex::default(),
            preview: Mutex::default(),
            metrics: Mutex::new(Metrics::default()),
            last_report: Mutex::new(None),
            update_state: Mutex::new(UpdateState::Idle),
            history: Mutex::new(CleanHistory::default()),
            clipboard_history: Mutex::new(ClipboardHistory::default()),
            trend: Mutex::new(Trend::default()),
            night_color: Mutex::new(crate::night_color::GammaController::default()),
            cleaning: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
            update_check_requested: AtomicBool::new(false),
            update_busy: AtomicBool::new(false),
            autostart_busy: AtomicBool::new(false),
            auto_clean_paused: AtomicBool::new(false),
            clipboard_paused: AtomicBool::new(false),
            night_color_paused: AtomicBool::new(false),
            night_color_refresh: AtomicBool::new(false),
            clipboard_ignore_seq: AtomicU32::new(0),
            clipboard_saver: Mutex::new(None),
            clipboard_save_error: Mutex::new(None),
            history_clear_requested: AtomicBool::new(false),
            history_clear_busy: AtomicBool::new(false),
            history_clear_result: Mutex::new(None),
            autostart_outcome: Mutex::new(None),
            clean_request: Mutex::new(None),
            clean_cv: Condvar::new(),
        }
    }

    /// Queue a manual clean of the given kind. Returns false when one is already queued/running.
    pub fn request_clean_kind(&self, kind: CleanKind) -> bool {
        let mut pending = self.clean_request.lock().unwrap_or_else(|e| e.into_inner());
        if pending.is_some() || self.cleaning.load(Ordering::SeqCst) {
            return false;
        }
        *pending = Some(CleanRequest { kind, manual: true });
        self.clean_cv.notify_one();
        true
    }

    /// Queue a manual full clean. Returns false when one is already queued/running.
    pub fn request_manual_clean(&self) -> bool {
        self.request_clean_kind(CleanKind::Full)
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

    /// Restore the original display gamma ramps and mark night color inactive.
    pub fn restore_night_color(&self) {
        *self.preview.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.night_color
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .restore();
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

    pub fn is_clipboard_paused(&self) -> bool {
        self.clipboard_paused.load(Ordering::SeqCst)
    }

    pub fn set_clipboard_paused(&self, paused: bool) {
        self.clipboard_paused.store(paused, Ordering::SeqCst);
    }

    pub fn is_night_color_paused(&self) -> bool {
        self.night_color_paused.load(Ordering::SeqCst)
    }

    pub fn set_night_color_paused(&self, paused: bool) {
        self.night_color_paused.store(paused, Ordering::SeqCst);
    }

    /// Ask the engine to re-apply the active night-color ramp promptly.
    pub fn request_night_color_refresh(&self) {
        self.night_color_refresh.store(true, Ordering::SeqCst);
        self.wake();
    }

    /// Consume a pending night-color refresh request.
    pub fn take_night_color_refresh(&self) -> bool {
        self.night_color_refresh.swap(false, Ordering::SeqCst)
    }

    /// Start the debounced background writer for clipboard history.
    pub fn start_clipboard_saver(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let worker = SaveWorker::spawn(
            Duration::from_millis(700),
            crate::clipboard_history::save,
            move |err| {
                if let Some(shared) = weak.upgrade() {
                    *shared
                        .clipboard_save_error
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(err);
                    post_to_ui(&shared, super::WM_APP_CLIPBOARD_SAVE_FAILED, 0, 0);
                }
            },
        );
        *self
            .clipboard_saver
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(worker);
    }

    /// Queue a clipboard history snapshot for debounced background persistence.
    pub fn schedule_clipboard_save(&self, snapshot: ClipboardHistory) {
        let guard = self
            .clipboard_saver
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = guard.as_ref() {
            worker.schedule(snapshot);
            return;
        }
        drop(guard);
        if let Err(err) = crate::clipboard_history::save(&snapshot) {
            *self
                .clipboard_save_error
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Some(err);
        }
    }

    /// Persist pending clipboard changes and stop the saver thread (idempotent).
    pub fn shutdown_clipboard_saver(&self) {
        let worker = self
            .clipboard_saver
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut worker) = worker {
            worker.flush();
            worker.shutdown();
        }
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

pub(super) fn post_to_ui(shared: &Shared, msg: u32, wparam: usize, lparam: isize) {
    if let Some(hwnd) = shared.hwnd() {
        unsafe {
            let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history;
    use std::sync::Arc;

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
            delta_30s: None,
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
    fn clipboard_pause_state_and_history_are_shared() {
        let shared = Shared::new(Config::default());
        assert!(!shared.is_clipboard_paused());
        assert_eq!(shared.clipboard_ignore_seq.load(Ordering::SeqCst), 0);
        shared.set_clipboard_paused(true);
        assert!(shared.is_clipboard_paused());
        shared.set_clipboard_paused(false);
        assert!(!shared.is_clipboard_paused());
        shared
            .clipboard_history
            .lock()
            .unwrap()
            .push_text("hello", "2026-12-19 10:00", 1);
        assert_eq!(shared.clipboard_history.lock().unwrap().items.len(), 1);
        shared.clipboard_ignore_seq.store(42, Ordering::SeqCst);
        assert_eq!(shared.clipboard_ignore_seq.load(Ordering::SeqCst), 42);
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
            delta_30s: None,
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
        candidate.general.tray_click_action = crate::config::TrayClickAction::Nothing;

        let result = commit_config(&shared, &candidate, Err("디스크 가득 참".into()));
        assert_eq!(result, Err("디스크 가득 참".into()));
        assert_eq!(*shared.config.lock().unwrap(), previous);

        let result = commit_config(&shared, &candidate, Ok(()));
        assert_eq!(result, Ok(()));
        assert_eq!(*shared.config.lock().unwrap(), candidate);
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

    #[test]
    fn request_clean_kind_queues_cache_purge_through_same_gate() {
        let shared = Shared::new(Config::default());
        assert!(shared.request_clean_kind(CleanKind::CachePurge));
        assert!(!shared.request_clean_kind(CleanKind::Full));
        assert!(!shared.request_manual_clean());
        let req = shared.take_clean_request().expect("cache request queued");
        assert_eq!(
            req,
            CleanRequest {
                kind: CleanKind::CachePurge,
                manual: true
            }
        );
        assert!(shared.cleaning.load(Ordering::SeqCst));
        assert!(shared.take_clean_request().is_none());
        assert!(!shared.request_clean_kind(CleanKind::CachePurge));
        shared.cleaning.store(false, Ordering::SeqCst);
        assert!(shared.request_clean_kind(CleanKind::CachePurge));
    }

    #[test]
    fn restore_night_color_is_noop_when_inactive() {
        let shared = Shared::new(Config::default());
        shared.restore_night_color();
        assert!(
            !shared
                .night_color
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_active()
        );
    }

    #[test]
    fn night_color_refresh_is_coalesced_and_consumed_once() {
        let shared = Shared::new(Config::default());
        assert!(!shared.take_night_color_refresh());
        shared.request_night_color_refresh();
        shared.request_night_color_refresh();
        assert!(shared.take_night_color_refresh());
        assert!(!shared.take_night_color_refresh());
    }
}
