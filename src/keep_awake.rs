//! Prevent sleep/display-off while the user wants the PC to stay awake.

use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE, GetSystemPowerStatus,
    SYSTEM_POWER_STATUS, SetThreadExecutionState,
};

pub fn desired_execution_state(enabled: bool, keep_display_on: bool) -> EXECUTION_STATE {
    if !enabled {
        return ES_CONTINUOUS;
    }
    let mut flags = ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0;
    if keep_display_on {
        flags |= ES_DISPLAY_REQUIRED.0;
    }
    EXECUTION_STATE(flags)
}

/// Apply or clear keep-awake state for the calling thread.
pub fn apply(enabled: bool, keep_display_on: bool) -> Result<(), String> {
    let flags = desired_execution_state(enabled, keep_display_on);
    let previous = unsafe { SetThreadExecutionState(flags) };
    if previous.0 == 0 {
        let code = unsafe { windows::Win32::Foundation::GetLastError().0 };
        Err(format!("SetThreadExecutionState 실패 (Win32 오류 {code})"))
    } else {
        Ok(())
    }
}

/// Clear keep-awake state (best effort, used during shutdown).
pub fn release() {
    let _ = apply(false, false);
}

/// Returns `Some(true)` on battery, `Some(false)` on AC power, `None` if unknown.
pub fn on_battery() -> Option<bool> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    match status.ACLineStatus {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

pub fn should_release_for_battery(
    enabled: bool,
    disable_on_battery: bool,
    on_battery: Option<bool>,
) -> bool {
    enabled && disable_on_battery && on_battery == Some(true)
}

/// Timed keep-awake duration in seconds; 0 means indefinite.
pub fn duration_seconds(minutes: u32) -> Option<u64> {
    (minutes > 0).then_some(minutes as u64 * 60)
}

pub fn format_remaining(total_secs: u64) -> String {
    let minutes = total_secs / 60;
    let seconds = total_secs % 60;
    if minutes >= 60 {
        format!("{}시간 {}분", minutes / 60, minutes % 60)
    } else if minutes > 0 {
        format!("{minutes}분 {seconds}초")
    } else {
        format!("{seconds}초")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};

    #[test]
    fn desired_state_sets_flags() {
        assert_eq!(desired_execution_state(false, true).0, ES_CONTINUOUS.0);
        assert_eq!(
            desired_execution_state(true, false).0,
            ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0
        );
        assert_eq!(
            desired_execution_state(true, true).0,
            ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0 | ES_DISPLAY_REQUIRED.0
        );
    }

    #[test]
    fn duration_seconds_maps_zero_to_none() {
        assert_eq!(duration_seconds(0), None);
        assert_eq!(duration_seconds(30), Some(1800));
        assert_eq!(duration_seconds(120), Some(7200));
    }

    #[test]
    fn formats_remaining_time() {
        assert_eq!(format_remaining(0), "0초");
        assert_eq!(format_remaining(45), "45초");
        assert_eq!(format_remaining(60), "1분 0초");
        assert_eq!(format_remaining(3599), "59분 59초");
        assert_eq!(format_remaining(3600), "1시간 0분");
        assert_eq!(format_remaining(3660), "1시간 1분");
    }

    #[test]
    fn battery_auto_release_only_on_battery_when_enabled() {
        assert!(should_release_for_battery(true, true, Some(true)));
        assert!(!should_release_for_battery(true, true, Some(false)));
        assert!(!should_release_for_battery(true, true, None));
        assert!(!should_release_for_battery(true, false, Some(true)));
        assert!(!should_release_for_battery(false, true, Some(true)));
    }
}
