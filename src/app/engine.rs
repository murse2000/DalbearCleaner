//! Background engine loop, cleaning execution and update worker threads.

use super::shared::post_to_ui;
use super::*;

pub(super) fn spawn_engine(shared: Arc<Shared>) {
    if let Err(err) = thread::Builder::new()
        .name("dalbear-engine".into())
        .spawn(move || engine_loop(shared))
    {
        log::error(&format!("정리 엔진 스레드 시작 실패: {err}"));
    }
}

const NIGHT_COLOR_REFRESH_SECS: u64 = 10;
const NIGHT_COLOR_RETRY_SECS: u64 = 5;

/// Decide whether the active night-color target should be (re)applied now.
/// System events force an immediate refresh, a mismatched display ramp (for
/// example after the OS reset gamma) re-applies on the next tick, failures
/// retry sooner, and normal operation still periodically re-applies as a fallback.
fn night_apply_due(
    refresh: bool,
    ramp_ok: bool,
    error_logged: bool,
    target_matches: bool,
    elapsed: Option<Duration>,
) -> bool {
    if refresh {
        return true;
    }
    if error_logged {
        return elapsed.is_none_or(|t| t >= Duration::from_secs(NIGHT_COLOR_RETRY_SECS));
    }
    if !target_matches || !ramp_ok {
        return true;
    }
    elapsed.is_none_or(|t| t >= Duration::from_secs(NIGHT_COLOR_REFRESH_SECS))
}

struct NightColorRuntime {
    target: Option<u32>,
    last_apply: Option<Instant>,
    error_logged: bool,
    fullscreen_paused: bool,
}

impl NightColorRuntime {
    fn new() -> Self {
        Self {
            target: None,
            last_apply: None,
            error_logged: false,
            fullscreen_paused: false,
        }
    }

    fn tick(
        &mut self,
        shared: &Shared,
        now_minutes: f64,
        date: crate::night_color::LocalDate,
        utc_offset_minutes: i32,
    ) {
        let refresh = shared.take_night_color_refresh();
        let mut gamma = shared.night_color.lock().unwrap_or_else(|e| e.into_inner());
        // Read the freshest config while holding the gamma lock so a UI disable
        // commit cannot be overwritten by a stale snapshot.
        let cfg = shared
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .night_color
            .clone();
        let user_paused = shared.is_night_color_paused();
        let fullscreen_pause =
            cfg.enabled && cfg.pause_in_fullscreen && scheduler::is_exclusive_fullscreen_game();
        let target = if user_paused || fullscreen_pause {
            None
        } else {
            crate::night_color::quantized_target_kelvin_for(
                &cfg,
                now_minutes,
                date,
                utc_offset_minutes,
            )
        };
        match target {
            Some(kelvin) => {
                // Verify the hardware ramp each tick so gamma resets caused by
                // missed power/session events still recover within one second.
                let ramp_ok = gamma.is_active() && gamma.has_kelvin(kelvin as f64);
                let due = night_apply_due(
                    refresh,
                    ramp_ok,
                    self.error_logged,
                    self.target == Some(kelvin),
                    self.last_apply.map(|t| t.elapsed()),
                );
                if !due {
                    return;
                }
                if shared.shutdown.load(Ordering::SeqCst) {
                    gamma.restore();
                    self.target = None;
                    self.last_apply = None;
                    self.error_logged = false;
                    self.fullscreen_paused = false;
                    return;
                }
                match gamma.apply_kelvin(kelvin as f64) {
                    Ok(()) => {
                        if self.error_logged {
                            log::info("야간 색온도 적용 재개");
                        } else if self.fullscreen_paused {
                            log::info("전체 화면 게임 종료로 야간 색온도 재적용");
                        }
                        self.error_logged = false;
                        self.fullscreen_paused = false;
                        self.target = Some(kelvin);
                        self.last_apply = Some(Instant::now());
                    }
                    Err(err) => {
                        if !self.error_logged {
                            log::warn(&format!("야간 색온도 적용 실패: {err}"));
                            self.error_logged = true;
                        }
                        // Leave the failed target unapplied so it retries shortly.
                        self.last_apply = Some(Instant::now());
                    }
                }
            }
            None => {
                let was_active = gamma.is_active() || self.target.is_some();
                if was_active {
                    gamma.restore();
                }
                if fullscreen_pause && !user_paused {
                    if was_active {
                        if !self.fullscreen_paused {
                            log::info("전체 화면 게임 감지로 야간 색온도 일시 해제");
                        }
                        self.fullscreen_paused = true;
                    }
                } else {
                    self.fullscreen_paused = false;
                }
                self.target = None;
                self.last_apply = None;
                self.error_logged = false;
            }
        }
    }
}

fn engine_loop(shared: Arc<Shared>) {
    let start = Instant::now();
    let mut sampler = Sampler::new();
    let _ = sampler.sample(); // prime PDH counters
    let mut sched = SchedulerState::new(0);
    let mut next_tick = Instant::now();
    let mut last_auto_check: Option<u64> = None;
    let mut night = NightColorRuntime::new();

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
            shared
                .trend
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(metrics.phys_pct());
            *shared.metrics.lock().unwrap_or_else(|e| e.into_inner()) = metrics;
            post_to_ui(&shared, WM_APP_METRICS, 0, 0);

            let cfg = shared
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let now_secs = start.elapsed().as_secs();
            night.tick(
                &shared,
                crate::util::local_minutes_of_day(),
                crate::night_color::local_date(),
                crate::night_color::local_utc_offset_minutes(),
            );

            let auto_relevant = cfg.auto_clean.physical_percent_enabled
                || cfg.auto_clean.pagefile_percent_enabled
                || cfg.auto_clean.working_set_percent_enabled
                || cfg.auto_clean.interval_enabled
                || cfg.auto_clean.cache_purge_enabled;
            if !shared.is_auto_paused() && auto_relevant {
                let fullscreen = cfg.auto_clean.skip_fullscreen
                    && (scheduler::is_fullscreen_foreground() || scheduler::is_presentation_mode());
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
    shared.restore_night_color();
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

pub(super) fn spawn_install_update(shared: Arc<Shared>, update: AvailableUpdate) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_apply_due_handles_refresh_target_changes_and_periodic_sync() {
        assert!(night_apply_due(
            true,
            true,
            false,
            true,
            Some(Duration::ZERO)
        ));
        assert!(night_apply_due(
            false,
            true,
            false,
            false,
            Some(Duration::ZERO)
        ));
        assert!(night_apply_due(
            false,
            false,
            false,
            true,
            Some(Duration::ZERO)
        ));
        assert!(night_apply_due(false, true, false, true, None));
        assert!(!night_apply_due(
            false,
            true,
            false,
            true,
            Some(Duration::from_secs(NIGHT_COLOR_REFRESH_SECS - 1))
        ));
        assert!(night_apply_due(
            false,
            true,
            false,
            true,
            Some(Duration::from_secs(NIGHT_COLOR_REFRESH_SECS))
        ));
    }

    #[test]
    fn night_apply_due_retries_failures_sooner() {
        assert!(!night_apply_due(
            false,
            true,
            true,
            true,
            Some(Duration::from_secs(NIGHT_COLOR_RETRY_SECS - 1))
        ));
        assert!(night_apply_due(
            false,
            true,
            true,
            true,
            Some(Duration::from_secs(NIGHT_COLOR_RETRY_SECS))
        ));
        assert!(night_apply_due(
            true,
            false,
            true,
            false,
            Some(Duration::ZERO)
        ));
    }
}
