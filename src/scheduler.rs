//! Pure auto-clean policy evaluation and full-screen detection.

use crate::config::AutoCleanConfig;
use crate::memory::Metrics;

pub const USAGE_COOLDOWN_SECS: u64 = 300;
pub const CACHE_PURGE_COOLDOWN_SECS: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanAction {
    None,
    /// Clean the targets selected in settings.
    Full,
    /// Anti-stutter: purge the standby cache only.
    CachePurge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchedulerState {
    pressure: [Option<(u32, u64)>; 3],
    cache_since: Option<(u64, u64)>,
    last_sample: Option<u64>,
    pub start_secs: u64,
    pub last_clean_secs: Option<u64>,
    pub last_usage_clean_secs: Option<u64>,
    pub last_cache_purge_secs: Option<u64>,
}

impl SchedulerState {
    pub fn new(start_secs: u64) -> Self {
        Self {
            pressure: [None; 3],
            cache_since: None,
            last_sample: None,
            start_secs,
            last_clean_secs: None,
            last_usage_clean_secs: None,
            last_cache_purge_secs: None,
        }
    }

    pub fn reset_pressure(&mut self) {
        self.cache_since = None;
        self.pressure = [None; 3];
        self.last_sample = None;
    }

    fn sustained(&mut self, cfg: &AutoCleanConfig, m: &Metrics, now: u64) -> bool {
        if self
            .last_sample
            .is_some_and(|t| now.abs_diff(t) > 2 || now < t)
        {
            self.reset_pressure();
        }
        self.last_sample = Some(now);
        let readings = [
            (
                cfg.physical_percent_enabled,
                cfg.physical_percent,
                m.phys_pct(),
            ),
            (
                cfg.pagefile_percent_enabled,
                cfg.pagefile_percent,
                m.commit_pct(),
            ),
            (
                cfg.working_set_percent_enabled,
                cfg.working_set_percent,
                m.ws_pct(),
            ),
        ];
        let mut due = false;
        for (slot, (enabled, limit, value)) in self.pressure.iter_mut().zip(readings) {
            if !enabled || value <= limit as f64 {
                *slot = None;
                continue;
            }
            let (previous, since) = slot.get_or_insert((limit, now));
            if *previous != limit {
                *slot = Some((limit, now));
                continue;
            }
            due |= now.saturating_sub(*since) >= 5;
        }
        due
    }

    /// Any full clean (manual or automatic) resets the interval and usage cooldown.
    pub fn on_full_clean(&mut self, now_secs: u64) {
        self.reset_pressure();
        self.last_clean_secs = Some(now_secs);
        self.last_usage_clean_secs = Some(now_secs);
    }

    pub fn on_manual_clean(&mut self, now_secs: u64) {
        self.on_full_clean(now_secs);
    }

    pub fn on_cache_purge(&mut self, now_secs: u64) {
        self.reset_pressure();
        self.last_cache_purge_secs = Some(now_secs);
    }
}

fn cooldown_ok(last: Option<u64>, now: u64, cooldown: u64) -> bool {
    match last {
        None => true,
        Some(t) => now.saturating_sub(t) >= cooldown,
    }
}

/// Decide what automatic cleaning (if any) should run right now.
pub fn evaluate(
    cfg: &AutoCleanConfig,
    m: &Metrics,
    now_secs: u64,
    st: &mut SchedulerState,
    fullscreen: bool,
    any_targets: bool,
) -> CleanAction {
    if fullscreen && cfg.skip_fullscreen {
        st.reset_pressure();
        return CleanAction::None;
    }

    // Anti-stutter cache purge: only when BOTH thresholds are met.
    let high = cfg.cache_purge_enabled
        && m.total_phys > 0
        && m.cached_mb() >= cfg.cache_min_mb as u64
        && m.free_mb() < cfg.free_max_mb as u64;
    if !high {
        st.cache_since = None;
    } else if st
        .cache_since
        .is_none_or(|(_, last)| now_secs.abs_diff(last) > 2)
    {
        st.cache_since = Some((now_secs, now_secs));
    }
    if let Some((since, last)) = &mut st.cache_since {
        *last = now_secs;
        if now_secs.saturating_sub(*since) >= 5
            && cooldown_ok(
                st.last_cache_purge_secs,
                now_secs,
                CACHE_PURGE_COOLDOWN_SECS,
            )
        {
            return CleanAction::CachePurge;
        }
    }

    if !any_targets {
        st.pressure = [None; 3];
        return CleanAction::None;
    }

    let usage_trigger = st.sustained(cfg, m, now_secs);

    if usage_trigger && cooldown_ok(st.last_usage_clean_secs, now_secs, USAGE_COOLDOWN_SECS) {
        return CleanAction::Full;
    }

    if cfg.interval_enabled {
        let baseline = st.last_clean_secs.unwrap_or(st.start_secs);
        let interval = cfg.interval_minutes as u64 * 60;
        if now_secs >= baseline.saturating_add(interval) {
            return CleanAction::Full;
        }
    }

    CleanAction::None
}

/// True when the foreground window rectangle covers the whole monitor rectangle.
pub fn rect_covers_monitor(win: (i32, i32, i32, i32), monitor: (i32, i32, i32, i32)) -> bool {
    win.0 <= monitor.0 && win.1 <= monitor.1 && win.2 >= monitor.2 && win.3 >= monitor.3
}

/// Shell/desktop/overlay window classes that must never count as a
/// full-screen app. This includes the Windows 11 task switcher/task view host
/// (`XamlExplorerHostIslandWindow`), which is a normal monitor-sized window
/// while Win+Tab/Alt+Tab is open even though no fullscreen app is running.
pub fn is_ignored_shell_class(class: &str) -> bool {
    matches!(
        class,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "MultitaskingViewFrame"
            | "TaskSwitcherWnd"
            | "Wnd_StartFeed"
            | "Shell_InputSwitchTopLevelWindow"
            | "ApplicationManager_DesktopShellWindow"
            | "ScreenClippingHost"
            | "CEF-OSC-WIDGET"
    )
}

/// True when Windows Presentation Settings are applied system-wide.
/// Kept separate from foreground fullscreen detection so a global presentation
/// state never disables night color while working in another window.
pub fn is_presentation_mode() -> bool {
    use windows::Win32::UI::Shell::{QUNS_PRESENTATION_MODE, SHQueryUserNotificationState};
    unsafe { SHQueryUserNotificationState().is_ok_and(|state| state == QUNS_PRESENTATION_MODE) }
}

fn quns_state_is_exclusive_game(
    state: windows::Win32::UI::Shell::QUERY_USER_NOTIFICATION_STATE,
) -> bool {
    use windows::Win32::UI::Shell::QUNS_RUNNING_D3D_FULL_SCREEN;
    state == QUNS_RUNNING_D3D_FULL_SCREEN
}

/// True only for an exclusive-mode Direct3D fullscreen game.
/// Browser/video fullscreen windows and maximized apps are normal desktop
/// windows; pausing night color for them would toggle the color temperature
/// whenever focus moves between monitors. Exclusive D3D state is also global
/// for the running game, so switching focus does not flap it.
pub fn is_exclusive_fullscreen_game() -> bool {
    use windows::Win32::UI::Shell::SHQueryUserNotificationState;
    unsafe { SHQueryUserNotificationState().is_ok_and(quns_state_is_exclusive_game) }
}

/// True when the foreground window covers its monitor as a fullscreen app.
/// A maximized captioned window is not counted even when a hidden taskbar lets
/// its window rectangle reach the monitor edges.
pub fn is_fullscreen_geometry(
    win: (i32, i32, i32, i32),
    monitor: (i32, i32, i32, i32),
    zoomed: bool,
    has_caption: bool,
) -> bool {
    rect_covers_monitor(win, monitor) && !(zoomed && has_caption)
}

/// Heuristic: the foreground window is a fullscreen game, video or
/// presentation. Only the actual foreground window is considered, never global
/// notification states that remain set for a fullscreen window on another
/// monitor or in the background.
pub fn is_fullscreen_foreground() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, IsZoomed,
        WS_CAPTION,
    };

    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            return false;
        }

        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(foreground, &mut class_buf);
        if len > 0 {
            let class = String::from_utf16_lossy(&class_buf[..len as usize]);
            if is_ignored_shell_class(&class) {
                return false;
            }
        }

        let mut wr = RECT::default();
        if GetWindowRect(foreground, &mut wr).is_err() {
            return false;
        }
        let monitor = MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST);
        if monitor.0.is_null() {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut mi).as_bool() {
            return false;
        }
        let win = (wr.left, wr.top, wr.right, wr.bottom);
        let mon = (
            mi.rcMonitor.left,
            mi.rcMonitor.top,
            mi.rcMonitor.right,
            mi.rcMonitor.bottom,
        );
        let zoomed = IsZoomed(foreground).as_bool();
        let style = GetWindowLongW(foreground, GWL_STYLE) as u32;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        is_fullscreen_geometry(win, mon, zoomed, has_caption)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::MIB;

    /// 16 GiB machine with 8 GiB free (50% physical usage), commit 20 GiB.
    fn metrics(commit_pct: f64, ws_pct: f64, cached_mb: u64, free_mb: u64) -> Metrics {
        let total = 16 * 1024 * MIB;
        let commit_total = 20 * 1024 * MIB;
        Metrics {
            total_phys: total,
            avail_phys: free_mb * MIB,
            commit_total,
            commit_used: (commit_total as f64 * commit_pct / 100.0) as u64,
            ws_total: (total as f64 * ws_pct / 100.0) as u64,
            cached_bytes: cached_mb * MIB,
        }
    }

    fn base_cfg() -> AutoCleanConfig {
        AutoCleanConfig {
            skip_fullscreen: true,
            ..Default::default()
        }
    }

    #[test]
    fn spikes_dips_fullscreen_and_sample_gaps_reset_pressure() {
        let mut cfg = base_cfg();
        cfg.physical_percent_enabled = true;
        cfg.physical_percent = 80;
        let mut st = SchedulerState::new(0);
        for t in (0..14).chain(20..=25) {
            let m = Metrics {
                total_phys: 100,
                avail_phys: if t == 4 { 20 } else { 5 },
                ..Default::default()
            };
            let action = evaluate(&cfg, &m, t, &mut st, t == 9, true);
            assert_eq!(
                action,
                if t == 25 {
                    CleanAction::Full
                } else {
                    CleanAction::None
                }
            );
        }
    }

    #[test]
    fn defaults_do_nothing() {
        let cfg = base_cfg();
        let m = metrics(99.0, 99.0, 8000, 100);
        let mut st = SchedulerState::new(0);
        assert_eq!(
            evaluate(&cfg, &m, 10_000, &mut st, false, true),
            CleanAction::None
        );
    }

    #[test]
    fn physical_threshold_triggers_full_clean() {
        let mut cfg = base_cfg();
        cfg.physical_percent_enabled = true;
        cfg.physical_percent = 90;
        // Total is divisible by 20 so 5% and 10% are exact in bytes.
        let total = 16_000 * MIB;
        // 95% used => free 5% = 800 MB of 16000 MB
        let m = Metrics {
            total_phys: total,
            avail_phys: total / 20,
            commit_total: total,
            commit_used: 0,
            ws_total: 0,
            cached_bytes: 0,
        };
        let mut st = SchedulerState::new(0);
        for t in 5..10 {
            assert_eq!(
                evaluate(&cfg, &m, t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &m, 10, &mut st, false, true),
            CleanAction::Full
        );

        // Exactly 90% is not "over 90%".
        let m90 = Metrics {
            avail_phys: total / 10,
            ..m
        };
        assert_eq!(
            evaluate(&cfg, &m90, 10, &mut st, false, true),
            CleanAction::None
        );
    }

    #[test]
    fn pagefile_and_working_set_thresholds_trigger() {
        let total = 16 * 1024 * MIB;
        let base = Metrics {
            total_phys: total,
            avail_phys: total / 2,
            commit_total: 1000,
            commit_used: 900,
            ws_total: 0,
            cached_bytes: 0,
        };
        let mut st = SchedulerState::new(0);

        let mut cfg = base_cfg();
        cfg.pagefile_percent_enabled = true;
        cfg.pagefile_percent = 85;
        for t in 5..10 {
            assert_eq!(
                evaluate(&cfg, &base, t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &base, 10, &mut st, false, true),
            CleanAction::Full
        );

        let mut cfg = base_cfg();
        cfg.working_set_percent_enabled = true;
        cfg.working_set_percent = 80;
        let m = Metrics {
            ws_total: total * 81 / 100,
            ..base
        };
        for t in 5..10 {
            assert_eq!(
                evaluate(&cfg, &m, t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &m, 10, &mut st, false, true),
            CleanAction::Full
        );
    }

    #[test]
    fn usage_cooldown_prevents_back_to_back_cleans() {
        let mut cfg = base_cfg();
        cfg.physical_percent_enabled = true;
        cfg.physical_percent = 50;
        let total = 16 * 1024 * MIB;
        let m = Metrics {
            total_phys: total,
            avail_phys: total / 4, // 75% used
            commit_total: total,
            commit_used: 0,
            ws_total: 0,
            cached_bytes: 0,
        };
        let mut st = SchedulerState::new(0);
        for t in 95..100 {
            assert_eq!(
                evaluate(&cfg, &m, t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &m, 100, &mut st, false, true),
            CleanAction::Full
        );
        st.on_full_clean(100);
        for t in 390..399 {
            assert_eq!(
                evaluate(&cfg, &m, t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &m, 399, &mut st, false, true),
            CleanAction::None
        );
        assert_eq!(
            evaluate(&cfg, &m, 400, &mut st, false, true),
            CleanAction::Full
        );
    }

    #[test]
    fn interval_cleans_regardless_of_usage() {
        let mut cfg = base_cfg();
        cfg.interval_enabled = true;
        cfg.interval_minutes = 5;
        let m = metrics(10.0, 10.0, 0, 8000);
        let mut st = SchedulerState::new(100);
        assert_eq!(
            evaluate(&cfg, &m, 399, &mut st, false, true),
            CleanAction::None
        );
        assert_eq!(
            evaluate(&cfg, &m, 400, &mut st, false, true),
            CleanAction::Full
        );
        st.on_full_clean(400);
        assert_eq!(
            evaluate(&cfg, &m, 699, &mut st, false, true),
            CleanAction::None
        );
        assert_eq!(
            evaluate(&cfg, &m, 700, &mut st, false, true),
            CleanAction::Full
        );
        // A manual clean also resets the interval baseline.
        st.on_manual_clean(750);
        assert_eq!(
            evaluate(&cfg, &m, 1049, &mut st, false, true),
            CleanAction::None
        );
        assert_eq!(
            evaluate(&cfg, &m, 1050, &mut st, false, true),
            CleanAction::Full
        );
    }

    #[test]
    fn cache_purge_requires_both_thresholds_and_cooldown() {
        let mut cfg = base_cfg();
        cfg.cache_purge_enabled = true;
        cfg.cache_min_mb = 1024;
        cfg.free_max_mb = 4096;
        let total = 16 * 1024 * MIB;
        let make = |cached_mb: u64, free_mb: u64| Metrics {
            total_phys: total,
            avail_phys: free_mb * MIB,
            commit_total: total,
            commit_used: 0,
            ws_total: 0,
            cached_bytes: cached_mb * MIB,
        };
        let mut st = SchedulerState::new(0);

        // Only cache condition met -> no purge.
        assert_eq!(
            evaluate(&cfg, &make(2000, 4096), 10, &mut st, false, true),
            CleanAction::None
        );
        // Only free condition met -> no purge.
        assert_eq!(
            evaluate(&cfg, &make(1023, 1000), 10, &mut st, false, true),
            CleanAction::None
        );
        for t in 5..10 {
            assert_eq!(
                evaluate(&cfg, &make(1024, 4095), t, &mut st, false, false),
                CleanAction::None
            );
        }
        // Both met -> purge, even when no clean targets are enabled.
        assert_eq!(
            evaluate(&cfg, &make(1024, 4095), 10, &mut st, false, false),
            CleanAction::CachePurge
        );
        st.on_cache_purge(10);
        for t in 64..69 {
            assert_eq!(
                evaluate(&cfg, &make(2000, 1000), t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &make(2000, 1000), 69, &mut st, false, true),
            CleanAction::None
        );
        assert_eq!(
            evaluate(&cfg, &make(2000, 1000), 70, &mut st, false, true),
            CleanAction::CachePurge
        );
    }

    #[test]
    fn cache_spikes_and_invalid_samples_do_not_trigger() {
        let mut cfg = base_cfg();
        cfg.cache_purge_enabled = true;
        cfg.cache_min_mb = 1024;
        cfg.free_max_mb = 4096;
        let mut st = SchedulerState::new(0);
        for tick in 0..=10 {
            let mut m = metrics(50., 50., 2048, 1000);
            if tick == 4 {
                m.total_phys = 0;
            }
            let action = evaluate(&cfg, &m, tick, &mut st, false, false);
            assert_eq!(
                action,
                if tick == 10 {
                    CleanAction::CachePurge
                } else {
                    CleanAction::None
                }
            );
        }
    }

    #[test]
    fn cache_purge_takes_priority_over_full_clean() {
        let mut cfg = base_cfg();
        cfg.cache_purge_enabled = true;
        cfg.cache_min_mb = 1024;
        cfg.free_max_mb = 4096;
        cfg.physical_percent_enabled = true;
        cfg.physical_percent = 30;
        let total = 16 * 1024 * MIB;
        let m = Metrics {
            total_phys: total,
            avail_phys: 1000 * MIB,
            commit_total: total,
            commit_used: 0,
            ws_total: 0,
            cached_bytes: 2048 * MIB,
        };
        let mut st = SchedulerState::new(0);
        for t in 5..10 {
            assert_eq!(
                evaluate(&cfg, &m, t, &mut st, false, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &m, 10, &mut st, false, true),
            CleanAction::CachePurge
        );
    }

    #[test]
    fn fullscreen_skips_all_automatic_cleaning_unless_disabled() {
        let mut cfg = base_cfg();
        cfg.cache_purge_enabled = true;
        cfg.cache_min_mb = 1024;
        cfg.free_max_mb = 4096;
        cfg.physical_percent_enabled = true;
        cfg.physical_percent = 30;
        cfg.interval_enabled = true;
        cfg.interval_minutes = 5;
        let total = 16 * 1024 * MIB;
        let m = Metrics {
            total_phys: total,
            avail_phys: 1000 * MIB,
            commit_total: total,
            commit_used: 0,
            ws_total: 0,
            cached_bytes: 2048 * MIB,
        };
        let mut st = SchedulerState::new(0);
        assert_eq!(
            evaluate(&cfg, &m, 10_000, &mut st, true, true),
            CleanAction::None
        );

        cfg.skip_fullscreen = false;
        cfg.interval_enabled = false;
        for t in 9995..10000 {
            assert_eq!(
                evaluate(&cfg, &m, t, &mut st, true, true),
                CleanAction::None
            );
        }
        assert_eq!(
            evaluate(&cfg, &m, 10_000, &mut st, true, true),
            CleanAction::CachePurge
        );
    }

    #[test]
    fn no_targets_disables_full_clean_but_not_cache_purge() {
        let mut cfg = base_cfg();
        cfg.physical_percent_enabled = true;
        cfg.physical_percent = 30;
        cfg.interval_enabled = true;
        cfg.interval_minutes = 5;
        let total = 16 * 1024 * MIB;
        let m = Metrics {
            total_phys: total,
            avail_phys: 1000 * MIB,
            commit_total: total,
            commit_used: 0,
            ws_total: 0,
            cached_bytes: 0,
        };
        let mut st = SchedulerState::new(0);
        assert_eq!(
            evaluate(&cfg, &m, 10_000, &mut st, false, false),
            CleanAction::None
        );
    }

    #[test]
    fn fullscreen_geometry_helpers() {
        assert!(rect_covers_monitor((0, 0, 1920, 1080), (0, 0, 1920, 1080)));
        assert!(rect_covers_monitor(
            (-10, -10, 1930, 1090),
            (0, 0, 1920, 1080)
        ));
        assert!(!rect_covers_monitor((0, 0, 1920, 1040), (0, 0, 1920, 1080)));
        assert!(is_fullscreen_geometry(
            (0, 0, 1920, 1080),
            (0, 0, 1920, 1080),
            false,
            false
        ));
        // Borderless fullscreen windows may be maximized without a caption.
        assert!(is_fullscreen_geometry(
            (-10, -10, 1930, 1090),
            (0, 0, 1920, 1080),
            true,
            false
        ));
        // A normal maximized window with auto-hide taskbar is not fullscreen.
        assert!(!is_fullscreen_geometry(
            (0, 0, 1920, 1080),
            (0, 0, 1920, 1080),
            true,
            true
        ));
        assert!(is_ignored_shell_class("Progman"));
        assert!(is_ignored_shell_class("Shell_TrayWnd"));
        assert!(is_ignored_shell_class("XamlExplorerHostIslandWindow"));
        assert!(is_ignored_shell_class("MultitaskingViewFrame"));
        assert!(is_ignored_shell_class("TaskSwitcherWnd"));
        assert!(is_ignored_shell_class("CEF-OSC-WIDGET"));
        assert!(!is_ignored_shell_class("UnityWndClass"));
        assert!(!is_ignored_shell_class("Chrome_WidgetWin_1"));

        use windows::Win32::UI::Shell::{
            QUNS_ACCEPTS_NOTIFICATIONS, QUNS_BUSY, QUNS_PRESENTATION_MODE,
            QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        // Only exclusive D3D games pause night color; browser/video fullscreen
        // (QUNS_BUSY) and presentation mode must not toggle it.
        assert!(quns_state_is_exclusive_game(QUNS_RUNNING_D3D_FULL_SCREEN));
        assert!(!quns_state_is_exclusive_game(QUNS_BUSY));
        assert!(!quns_state_is_exclusive_game(QUNS_PRESENTATION_MODE));
        assert!(!quns_state_is_exclusive_game(QUNS_ACCEPTS_NOTIFICATIONS));
    }
}
