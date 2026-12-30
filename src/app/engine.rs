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

struct NightColorRuntime {
    target: Option<u32>,
    error_logged: bool,
    fullscreen_paused: bool,
}

impl NightColorRuntime {
    fn new() -> Self {
        Self {
            target: None,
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
        let (cfg, smart) = {
            let c = shared.config.lock().unwrap_or_else(|e| e.into_inner());
            (c.night_color.clone(), c.smart.clone())
        };
        let excluded = cfg.enabled && crate::clipboard::is_excluded_process(&smart.exceptions);
        let user_paused = shared.is_night_color_paused();
        let fullscreen_pause =
            cfg.enabled && cfg.pause_in_fullscreen && scheduler::is_exclusive_fullscreen_game();
        let preview = {
            let mut p = shared.preview.lock().unwrap_or_else(|e| e.into_inner());
            if user_paused
                || fullscreen_pause
                || excluded
                || p.as_ref()
                    .is_some_and(|(_, _, until)| Instant::now() >= *until)
            {
                *p = None;
            }
            p.clone()
        };
        let target = if user_paused || fullscreen_pause || excluded {
            None
        } else {
            crate::night_color::quantized_target_kelvin_for(
                &cfg,
                now_minutes,
                date,
                utc_offset_minutes,
            )
        };
        match target.or_else(|| preview.as_ref().map(|(_, k, _)| *k as u32)) {
            Some(kelvin) => {
                if shared.shutdown.load(Ordering::SeqCst) {
                    gamma.restore();
                    self.target = None;
                    self.error_logged = false;
                    self.fullscreen_paused = false;
                    return;
                }
                match gamma.apply_kelvin(
                    target,
                    refresh,
                    &smart,
                    preview.as_ref().map(|(id, k, _)| (id.as_str(), *k)),
                ) {
                    Ok(()) => {
                        if self.error_logged {
                            log::info("야간 색온도 적용 재개");
                        } else if self.fullscreen_paused {
                            log::info("전체 화면 게임 종료로 야간 색온도 재적용");
                        }
                        self.error_logged = false;
                        self.fullscreen_paused = false;
                        self.target = Some(kelvin);
                    }
                    Err(err) => {
                        if !self.error_logged {
                            log::warn(&format!("야간 색온도 적용 실패: {err}"));
                            self.error_logged = true;
                        }
                    }
                }
            }
            None => {
                let was_active = gamma.is_active() || self.target.is_some();
                if was_active || self.error_logged {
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
                self.error_logged = false;
            }
        }
    }
}

fn engine_loop(shared: Arc<Shared>) {
    let start = Instant::now();
    let mut sampler = Sampler::new();
    let mut tracker = crate::smart::Tracker::default();
    let mut last_scan = None::<u64>;
    let mut sched = SchedulerState::new(0);
    let mut next_tick = Instant::now();
    let mut last_auto_check: Option<u64> = None;
    let mut follow_up: Option<FollowUp> = None;
    let mut night = NightColorRuntime::new();

    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }

        if let Some(req) = shared.take_clean_request() {
            follow_up = Some(run_clean(&shared, &mut sched, &start, req.kind, req.manual));
            next_tick = Instant::now();
            continue;
        }

        if shared.update_check_requested.swap(false, Ordering::SeqCst) && shared.begin_update_work()
        {
            spawn_update_check(shared.clone(), true);
        }

        if shared.take_history_clear_request() {
            let result = clear_history_with(&shared, history::save);
            if result.is_ok() {
                follow_up = None;
            }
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
            let sampled_at = Instant::now();
            let cfg = shared
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            let now_secs = start.elapsed().as_secs();
            let visible = shared.hwnd().is_some_and(|hwnd| unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd).as_bool()
            });
            let scan = visible
                || cfg.auto_clean.working_set_percent_enabled
                || last_scan.is_none_or(|t| now_secs >= t + 5);
            let metrics = sampler.tick(scan);
            if scan {
                last_scan = Some(now_secs);
                tracker.observe(
                    now_secs,
                    &mut sampler.rows,
                    &mut shared.dashboard.lock().unwrap_or_else(|e| e.into_inner()),
                );
            }

            if let Some(delta) = FollowUp::observe(&mut follow_up, sampled_at, metrics) {
                let mut history = shared.history.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(last) = history.records.first_mut() {
                    last.delta_30s = Some(delta);
                    if !last.manual && cfg.smart.adaptive {
                        tracker.outcome(now_secs, delta);
                    }
                    let snapshot = history.clone();
                    drop(history);
                    if let Err(err) = history::save(&snapshot) {
                        log::warn(&format!("정리 기록 저장 실패: {err}"));
                    }
                    post_to_ui(&shared, WM_APP_HISTORY_UPDATED, 0, 0);
                }
            }
            shared
                .trend
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(metrics.phys_pct());
            *shared.metrics.lock().unwrap_or_else(|e| e.into_inner()) = metrics;
            post_to_ui(&shared, WM_APP_METRICS, 0, 0);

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
            let protected = cfg.smart.protect
                && (sampler.names.is_empty()
                    || sampler.names.iter().any(|n| cfg.smart.apps.contains(n)));
            let delay = tracker.blocked(now_secs, cfg.smart.adaptive);
            shared
                .dashboard
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .status = if shared.is_auto_paused() {
                "자동 정리 일시 정지"
            } else if protected {
                "보호 모드 · 자동 정리 보류"
            } else if delay {
                "확보 효과 낮음 · 자동 정리 보류"
            } else if !sampler.valid_cache {
                "캐시 측정 불가 · 자동 캐시 정리 보류"
            } else if !auto_relevant {
                "자동 정리 꺼짐"
            } else {
                "자동 정리 대기"
            }
            .into();
            if !shared.is_auto_paused() && auto_relevant && !protected && !delay {
                let fullscreen = cfg.auto_clean.skip_fullscreen
                    && (scheduler::is_fullscreen_foreground() || scheduler::is_presentation_mode());
                let mut policy = cfg.auto_clean.clone();
                policy.cache_purge_enabled &= sampler.valid_cache;
                let action = scheduler::evaluate(
                    &policy,
                    &metrics,
                    now_secs,
                    &mut sched,
                    fullscreen,
                    cfg.targets.any_enabled(),
                );
                let run = match action {
                    CleanAction::Full => Some((CleanKind::Full, false)),
                    CleanAction::CachePurge => Some((CleanKind::CachePurge, false)),
                    CleanAction::None => None,
                };
                if let Some((kind, manual)) = run {
                    if cfg.smart.protect
                        && !scan
                        && crate::memory::protection_active(&cfg.smart.apps)
                    {
                        sched.reset_pressure();
                        continue;
                    }
                    follow_up = Some(run_clean(&shared, &mut sched, &start, kind, manual));
                    next_tick = Instant::now();
                    continue;
                }
            } else {
                sched.reset_pressure();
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

// The engine is the sole history writer. A new clean supersedes the pending sample.
struct FollowUp {
    finished: Instant,
    before: u64,
}
impl FollowUp {
    fn observe(
        pending: &mut Option<Self>,
        sampled_at: Instant,
        m: crate::memory::Metrics,
    ) -> Option<i64> {
        let age = sampled_at
            .duration_since(pending.as_ref()?.finished)
            .as_secs();
        if age < 30 {
            return None;
        }
        let check = pending.take()?;
        if age >= 33 || m.total_phys == 0 || check.before == 0 {
            return None;
        }
        i64::try_from(i128::from(m.avail_phys) - i128::from(check.before)).ok()
    }
}

fn run_clean(
    shared: &Shared,
    sched: &mut SchedulerState,
    start: &Instant,
    kind: CleanKind,
    manual: bool,
) -> FollowUp {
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

    let check = FollowUp {
        finished: Instant::now(),
        before: report.available_before,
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
    check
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
    fn delayed_measurement_is_signed_once_and_expires() {
        let finished = Instant::now();
        let sample = crate::memory::Metrics {
            total_phys: 1000,
            avail_phys: 250,
            ..Default::default()
        };
        let mut pending = Some(FollowUp {
            finished,
            before: 300,
        });
        let at = |t| finished + Duration::from_secs(t);
        assert_eq!(FollowUp::observe(&mut pending, at(29), sample), None);
        assert_eq!(FollowUp::observe(&mut pending, at(30), sample), Some(-50));
        assert_eq!(FollowUp::observe(&mut pending, at(31), sample), None);
        pending = Some(FollowUp {
            finished,
            before: 100,
        });
        assert_eq!(FollowUp::observe(&mut pending, at(60), sample), None);
        assert!(pending.is_none());
    }
}
