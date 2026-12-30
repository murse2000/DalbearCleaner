//! Scheduled warm color temperature (night light) using display gamma ramps.

use crate::config::{NightColorConfig, NightScheduleMode};
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, EnumDisplayMonitors, GetDC, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFOEXW, ReleaseDC,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::SystemServices::TIME_ZONE_ID_DAYLIGHT;
use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
use windows::core::{BOOL, PCWSTR, w};

pub const DAY_KELVIN: f64 = 6500.0;
pub const GAMMA_RAMP_LEN: usize = 768;
pub type GammaRamp = [u16; GAMMA_RAMP_LEN];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Night warmth intensity (0 = neutral day, 1 = full night temperature).
pub fn night_factor(
    now_minutes: f64,
    start_minutes: f64,
    end_minutes: f64,
    transition_minutes: f64,
) -> f64 {
    let start = start_minutes.rem_euclid(1440.0);
    let end = end_minutes.rem_euclid(1440.0);
    if (start - end).abs() < f64::EPSILON {
        return 1.0;
    }
    let duration = (end - start).rem_euclid(1440.0);
    let now = now_minutes.rem_euclid(1440.0);
    let elapsed = (now - start).rem_euclid(1440.0);
    if elapsed >= duration {
        return 0.0;
    }
    let transition = transition_minutes.clamp(0.0, duration / 2.0);
    if transition <= 0.0 {
        return 1.0;
    }
    let warming = smoothstep(elapsed / transition);
    let cooling = smoothstep((duration - elapsed) / transition);
    warming.min(cooling)
}

/// Linearly interpolate between neutral day and the configured night Kelvin.
pub fn effective_kelvin(night_kelvin: u32, factor: f64) -> f64 {
    let factor = factor.clamp(0.0, 1.0);
    DAY_KELVIN + (night_kelvin as f64 - DAY_KELVIN) * factor
}

/// Kelvin to apply for the fixed schedule right now, or `None` when neutral.
pub fn target_kelvin(cfg: &NightColorConfig, now_minutes: f64) -> Option<f64> {
    if !cfg.enabled {
        return None;
    }
    target_kelvin_with_window(
        cfg,
        now_minutes,
        cfg.start_minute as f64,
        cfg.end_minute as f64,
    )
}

/// Kelvin to apply right now using the fixed or sunset/sunrise schedule.
pub fn target_kelvin_for(
    cfg: &NightColorConfig,
    now_minutes: f64,
    date: LocalDate,
    utc_offset_minutes: i32,
) -> Option<f64> {
    if !cfg.enabled {
        return None;
    }
    let (start, end) = match cfg.schedule_mode {
        NightScheduleMode::Fixed => (cfg.start_minute as f64, cfg.end_minute as f64),
        NightScheduleMode::SunsetSunrise => {
            sunrise_sunset_local_minutes(date, cfg.latitude, cfg.longitude, utc_offset_minutes)
                .map(|(sunrise, sunset)| (sunset, sunrise))
                .unwrap_or((cfg.start_minute as f64, cfg.end_minute as f64))
        }
    };
    target_kelvin_with_window(cfg, now_minutes, start, end)
}

fn target_kelvin_with_window(
    cfg: &NightColorConfig,
    now_minutes: f64,
    start_minutes: f64,
    end_minutes: f64,
) -> Option<f64> {
    night_curve_kelvin(
        now_minutes,
        start_minutes,
        end_minutes,
        cfg.transition_minutes as f64,
        cfg.night_kelvin as f64,
        cfg.late_night_kelvin as f64,
    )
}

/// Multi-stage curve: day -> evening target -> gradual late-night target -> day.
/// Returns `None` outside the night window or when the computed color is neutral.
pub fn night_curve_kelvin(
    now_minutes: f64,
    start_minutes: f64,
    end_minutes: f64,
    transition_minutes: f64,
    evening_kelvin: f64,
    late_kelvin: f64,
) -> Option<f64> {
    let start = start_minutes.rem_euclid(1440.0);
    let end = end_minutes.rem_euclid(1440.0);
    if (start - end).abs() < f64::EPSILON {
        return (evening_kelvin < DAY_KELVIN).then_some(evening_kelvin);
    }
    let duration = (end - start).rem_euclid(1440.0);
    let now = now_minutes.rem_euclid(1440.0);
    let elapsed = (now - start).rem_euclid(1440.0);
    if elapsed >= duration {
        return None;
    }
    let transition = transition_minutes.clamp(0.0, duration / 2.0);
    let middle = duration - 2.0 * transition;
    let temp = if transition <= 0.0 {
        let progress = elapsed / duration;
        evening_kelvin + (late_kelvin - evening_kelvin) * smoothstep(progress)
    } else if middle <= 0.0 {
        let remaining = if elapsed < duration / 2.0 {
            elapsed
        } else {
            duration - elapsed
        };
        DAY_KELVIN + (late_kelvin - DAY_KELVIN) * smoothstep(remaining / transition)
    } else if elapsed < transition {
        DAY_KELVIN + (evening_kelvin - DAY_KELVIN) * smoothstep(elapsed / transition)
    } else if elapsed >= duration - transition {
        DAY_KELVIN + (late_kelvin - DAY_KELVIN) * smoothstep((duration - elapsed) / transition)
    } else {
        let progress = (elapsed - transition) / middle;
        evening_kelvin + (late_kelvin - evening_kelvin) * smoothstep(progress)
    };
    (temp < DAY_KELVIN).then_some(temp)
}

fn quantize_target(target: Option<f64>) -> Option<u32> {
    target
        .map(|kelvin| ((kelvin / 10.0).round() * 10.0).clamp(0.0, DAY_KELVIN) as u32)
        .filter(|&kelvin| kelvin < DAY_KELVIN as u32)
}

/// Kelvin to apply right now quantized to 10K steps, or `None` when neutral.
pub fn quantized_target_kelvin(cfg: &NightColorConfig, now_minutes: f64) -> Option<u32> {
    quantize_target(target_kelvin(cfg, now_minutes))
}

/// Quantized target for the configured schedule on the given local date.
pub fn quantized_target_kelvin_for(
    cfg: &NightColorConfig,
    now_minutes: f64,
    date: LocalDate,
    utc_offset_minutes: i32,
) -> Option<u32> {
    quantize_target(target_kelvin_for(
        cfg,
        now_minutes,
        date,
        utc_offset_minutes,
    ))
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Day of year (1..=366) for a valid Gregorian date.
pub fn day_of_year(year: i32, month: u32, day: u32) -> Option<u32> {
    if !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let days = [
        31,
        if is_leap_year(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day > days[(month - 1) as usize] {
        return None;
    }
    Some(days[..(month - 1) as usize].iter().sum::<u32>() + day)
}

/// Local sunrise and sunset minutes since midnight for a date/location/timezone.
/// Returns `None` for polar day/night where the sun does not cross the horizon.
pub fn sunrise_sunset_local_minutes(
    date: LocalDate,
    latitude: f64,
    longitude: f64,
    utc_offset_minutes: i32,
) -> Option<(f64, f64)> {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return None;
    }
    let day = day_of_year(date.year, date.month, date.day)? as f64;
    let gamma = 2.0 * std::f64::consts::PI / 365.0 * (day - 1.0 + 0.5);
    let eqtime = 229.18
        * (0.000075 + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.001480 * (3.0 * gamma).sin();
    let lat = latitude.to_radians();
    let zenith = 90.833_f64.to_radians();
    let cos_ha = (zenith.cos() / (lat.cos() * decl.cos())) - lat.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return None;
    }
    let ha_deg = cos_ha.acos().to_degrees();
    let sunrise_utc = 720.0 - 4.0 * (longitude + ha_deg) - eqtime;
    let sunset_utc = 720.0 - 4.0 * (longitude - ha_deg) - eqtime;
    let offset = utc_offset_minutes as f64;
    Some((
        (sunrise_utc + offset).rem_euclid(1440.0),
        (sunset_utc + offset).rem_euclid(1440.0),
    ))
}

/// Current local calendar date.
pub fn local_date() -> LocalDate {
    let st = unsafe { GetLocalTime() };
    LocalDate {
        year: st.wYear as i32,
        month: st.wMonth as u32,
        day: st.wDay as u32,
    }
}

/// Current local UTC offset in minutes (east positive, including DST).
pub fn local_utc_offset_minutes() -> i32 {
    let mut tz = TIME_ZONE_INFORMATION::default();
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = if id == TIME_ZONE_ID_DAYLIGHT {
        tz.Bias + tz.DaylightBias
    } else {
        tz.Bias + tz.StandardBias
    };
    -bias
}

fn blackbody_raw(kelvin: f64) -> [f64; 3] {
    let temp = kelvin / 100.0;
    let red = if temp <= 66.0 {
        255.0
    } else {
        329.698727446 * (temp - 60.0).powf(-0.1332047592)
    };
    let green = if temp <= 66.0 {
        99.4708025861 * temp.ln() - 161.1195681661
    } else {
        288.1221695283 * (temp - 60.0).powf(-0.0755148492)
    };
    let blue = if temp >= 66.0 {
        255.0
    } else if temp <= 19.0 {
        0.0
    } else {
        138.5177312231 * (temp - 10.0).ln() - 305.0447927307
    };
    [
        red.clamp(0.0, 255.0),
        green.clamp(0.0, 255.0),
        blue.clamp(0.0, 255.0),
    ]
}

/// Normalized RGB multipliers for a blackbody-like color temperature.
/// Channels are anchored to 6500K white so the transition at the day boundary is continuous.
pub fn kelvin_rgb(kelvin: f64) -> [f64; 3] {
    if !kelvin.is_finite() || kelvin >= DAY_KELVIN {
        return [1.0, 1.0, 1.0];
    }
    let kelvin = kelvin.clamp(1000.0, DAY_KELVIN);
    let base = blackbody_raw(DAY_KELVIN);
    let raw = blackbody_raw(kelvin);
    [
        (raw[0] / base[0]).clamp(0.0, 1.0),
        (raw[1] / base[1]).clamp(0.0, 1.0),
        (raw[2] / base[2]).clamp(0.0, 1.0),
    ]
}

/// Build a 256-entry RGB gamma ramp for the given color temperature.
pub fn gamma_ramp(kelvin: f64) -> GammaRamp {
    let rgb = kelvin_rgb(kelvin);
    let mut ramp = [0u16; GAMMA_RAMP_LEN];
    for i in 0..256 {
        let base = (i * 257) as f64;
        ramp[i] = (base * rgb[0]).round().clamp(0.0, 65535.0) as u16;
        ramp[256 + i] = (base * rgb[1]).round().clamp(0.0, 65535.0) as u16;
        ramp[512 + i] = (base * rgb[2]).round().clamp(0.0, 65535.0) as u16;
    }
    ramp
}

/// Maximum per-entry difference tolerated when reading back a driver's ramp.
const RAMP_TOLERANCE: u16 = 2;

/// Compare a driver-reported ramp with the expected ramp within rounding tolerance.
pub fn ramp_matches(current: &GammaRamp, expected: &GammaRamp, tolerance: u16) -> bool {
    current
        .iter()
        .zip(expected.iter())
        .all(|(actual, wanted)| actual.abs_diff(*wanted) <= tolerance)
}

/// Owns the original display ramps captured on first use so they can be restored.
#[derive(Default)]
pub struct GammaController {
    originals: Vec<(String, GammaRamp)>,
    active: bool,
    failed: std::collections::HashMap<String, std::time::Instant>,
}

impl GammaController {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn apply_kelvin(
        &mut self,
        kelvin: Option<u32>,
        refresh: bool,
        options: &crate::smart::Options,
        preview: Option<(&str, i32)>,
    ) -> Result<(), String> {
        let displays = displays();
        let path = |id: &str| {
            displays
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.path.as_str())
        };
        self.sync(
            displays.iter().map(|d| d.id.clone()).collect(),
            std::time::Instant::now(),
            refresh,
            |id| {
                preview
                    .filter(|(key, _)| *key == id)
                    .map(|(_, k)| k)
                    .or_else(|| {
                        kelvin.map(|k| k as i32 + options.offsets.get(id).copied().unwrap_or(0))
                    })
                    .map(|k| gamma_ramp(k.clamp(2200, 6500) as f64))
            },
            |id| with_monitor_dc(path(id)?, get_device_ramp).flatten(),
            |id, value| {
                path(id)
                    .and_then(|p| with_monitor_dc(p, |dc| set_device_ramp(dc, value)))
                    .unwrap_or(false)
            },
        )
    }

    fn sync(
        &mut self,
        devices: Vec<String>,
        now: std::time::Instant,
        refresh: bool,
        target: impl Fn(&str) -> Option<GammaRamp>,
        mut read: impl FnMut(&str) -> Option<GammaRamp>,
        mut write: impl FnMut(&str, &GammaRamp) -> bool,
    ) -> Result<(), String> {
        self.failed.retain(|name, _| devices.contains(name));
        if devices.is_empty() {
            return Err("연결된 디스플레이가 없습니다".into());
        }
        for device in devices {
            let saved = self.originals.iter().position(|(name, _)| *name == device);
            let desired = target(&device);
            let Some(ramp) = desired.or_else(|| saved.map(|i| self.originals[i].1)) else {
                self.failed.remove(&device);
                continue;
            };
            let retry = refresh
                || self
                    .failed
                    .get(&device)
                    .is_none_or(|t| now.duration_since(*t).as_secs() >= 5);
            if !retry {
                continue;
            }
            let Some(current) = read(&device) else {
                self.failed.insert(device, now);
                continue;
            };
            if !ramp_matches(&current, &ramp, RAMP_TOLERANCE) {
                if !write(&device, &ramp) {
                    self.failed.insert(device, now);
                    continue;
                }
                if saved.is_none() {
                    self.originals.push((device.clone(), current));
                }
            }
            if desired.is_none()
                && let Some(i) = saved
            {
                self.originals.swap_remove(i);
            }
            self.failed.remove(&device);
        }
        self.active = !self.originals.is_empty();
        if !self.failed.is_empty() {
            return Err(format!(
                "감마 적용 실패 (5초 후 재시도): {}",
                self.failed.keys().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(())
    }

    /// Restore only displays that this controller modified to their captured ramp.
    pub fn restore(&mut self) {
        self.failed.clear();
        if !self.active && self.originals.is_empty() {
            return;
        }
        let displays = displays();
        let _ = self.sync(
            displays.iter().map(|d| d.id.clone()).collect(),
            std::time::Instant::now(),
            true,
            |_| None,
            |id| {
                with_monitor_dc(&displays.iter().find(|d| d.id == id)?.path, get_device_ramp)
                    .flatten()
            },
            |id, ramp| {
                displays
                    .iter()
                    .find(|d| d.id == id)
                    .and_then(|d| with_monitor_dc(&d.path, |dc| set_device_ramp(dc, ramp)))
                    .unwrap_or(false)
            },
        );
    }
}

unsafe extern "system" fn collect_monitor_name(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let names = unsafe { &mut *(lparam.0 as *mut Vec<String>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if unsafe { GetMonitorInfoW(hmonitor, &mut info.monitorInfo as *mut _) }.as_bool() {
        names.push(utf16_to_string(&info.szDevice));
    }
    BOOL(1)
}

fn utf16_to_string(units: &[u16]) -> String {
    let len = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..len])
}

pub struct Display {
    pub id: String,
    pub path: String,
    pub label: String,
}
pub fn displays() -> Vec<Display> {
    use windows::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};
    monitor_devices()
        .into_iter()
        .map(|path| {
            let mut info = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            let name = crate::util::wide(&path);
            let found = unsafe {
                EnumDisplayDevicesW(
                    PCWSTR(name.as_ptr()),
                    0,
                    &mut info,
                    windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME,
                )
            }
            .as_bool();
            let id = utf16_to_string(&info.DeviceID);
            let label = format!(
                "{}  {}",
                path.trim_start_matches(r"\\.\"),
                utf16_to_string(&info.DeviceString)
            );
            Display {
                id: if found && !id.is_empty() {
                    id
                } else {
                    path.clone()
                },
                path,
                label,
            }
        })
        .collect()
}
fn monitor_devices() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let lparam = LPARAM((&mut names as *mut Vec<String>) as isize);
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect_monitor_name), lparam);
    }
    names.retain(|name| !name.is_empty());
    names.sort();
    names.dedup();
    if names.is_empty() {
        names.push("PRIMARY".to_string());
    }
    names
}

fn with_monitor_dc<T>(device: &str, f: impl FnOnce(HDC) -> T) -> Option<T> {
    unsafe {
        if device == "PRIMARY" {
            let dc = GetDC(None);
            if dc.0.is_null() {
                return None;
            }
            let out = f(dc);
            let _ = ReleaseDC(None, dc);
            Some(out)
        } else {
            let name = crate::util::wide(device);
            let dc = CreateDCW(w!("DISPLAY"), PCWSTR(name.as_ptr()), PCWSTR::null(), None);
            if dc.0.is_null() {
                return None;
            }
            let out = f(dc);
            let _ = DeleteDC(dc);
            Some(out)
        }
    }
}

fn get_device_ramp(dc: HDC) -> Option<GammaRamp> {
    let mut ramp: GammaRamp = [0u16; GAMMA_RAMP_LEN];
    let ok = unsafe { GetDeviceGammaRamp(dc, ramp.as_mut_ptr().cast::<c_void>()) }.as_bool();
    ok.then_some(ramp)
}

fn set_device_ramp(dc: HDC, ramp: &GammaRamp) -> bool {
    unsafe { SetDeviceGammaRamp(dc, ramp.as_ptr().cast::<c_void>()) }.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NightColorConfig;

    #[test]
    fn night_factor_is_zero_by_day_and_one_at_night_across_midnight() {
        let start = 19.0 * 60.0;
        let end = 7.0 * 60.0;
        assert_eq!(night_factor(12.0 * 60.0, start, end, 60.0), 0.0);
        assert_eq!(night_factor(19.0 * 60.0, start, end, 60.0), 0.0);
        assert!((night_factor(19.5 * 60.0, start, end, 60.0) - 0.5).abs() < 1e-9);
        assert_eq!(night_factor(20.0 * 60.0, start, end, 60.0), 1.0);
        assert_eq!(night_factor(0.0, start, end, 60.0), 1.0);
        assert_eq!(night_factor(3.0 * 60.0, start, end, 60.0), 1.0);
        assert!((night_factor(6.5 * 60.0, start, end, 60.0) - 0.5).abs() < 1e-9);
        assert_eq!(night_factor(7.0 * 60.0, start, end, 60.0), 0.0);
        assert_eq!(night_factor(8.0 * 60.0, start, end, 60.0), 0.0);
    }

    #[test]
    fn night_factor_handles_zero_transition_and_full_day_schedule() {
        let start = 22.0 * 60.0;
        let end = 6.0 * 60.0;
        assert_eq!(night_factor(22.0 * 60.0, start, end, 0.0), 1.0);
        assert_eq!(night_factor(12.0 * 60.0, start, end, 0.0), 0.0);
        assert_eq!(night_factor(12.0 * 60.0, 600.0, 600.0, 60.0), 1.0);
        // Transition longer than half the night window is clamped to the window midpoint.
        let f = night_factor(2.0 * 60.0, start, end, 9999.0);
        assert!((f - 1.0).abs() < 1e-9, "{f}");
    }

    #[test]
    fn effective_kelvin_interpolates_and_target_requires_enabled_night() {
        assert_eq!(effective_kelvin(3400, 0.0), 6500.0);
        assert_eq!(effective_kelvin(3400, 1.0), 3400.0);
        assert!((effective_kelvin(3400, 0.5) - 4950.0).abs() < 1e-9);

        let cfg = NightColorConfig {
            enabled: true,
            ..NightColorConfig::default()
        };
        assert_eq!(target_kelvin(&cfg, 12.0 * 60.0), None);
        let night = target_kelvin(&cfg, 23.0 * 60.0).expect("night target");
        assert!((night - 3248.8).abs() < 1e-6, "{night}");
        let disabled = NightColorConfig::default();
        assert_eq!(target_kelvin(&disabled, 23.0 * 60.0), None);
    }

    #[test]
    fn night_curve_has_day_evening_late_and_cooling_stages() {
        let curve = |minutes: f64| {
            night_curve_kelvin(minutes, 19.0 * 60.0, 7.0 * 60.0, 60.0, 3400.0, 2700.0)
        };
        assert_eq!(curve(12.0 * 60.0), None);
        assert_eq!(curve(19.0 * 60.0), None);
        assert!((curve(19.5 * 60.0).unwrap() - 4950.0).abs() < 1e-6);
        assert_eq!(curve(20.0 * 60.0), Some(3400.0));
        assert!((curve(1.0 * 60.0).unwrap() - 3050.0).abs() < 1e-6);
        assert_eq!(curve(6.0 * 60.0), Some(2700.0));
        assert!((curve(6.5 * 60.0).unwrap() - 4600.0).abs() < 1e-6);
        assert_eq!(curve(7.0 * 60.0), None);
    }

    #[test]
    fn night_curve_edges_and_single_target_equivalence() {
        // Zero transition: immediate evening target, then gradual late-night deepening.
        assert_eq!(
            night_curve_kelvin(19.0 * 60.0, 19.0 * 60.0, 7.0 * 60.0, 0.0, 3400.0, 2700.0),
            Some(3400.0)
        );
        let later =
            night_curve_kelvin(23.0 * 60.0, 19.0 * 60.0, 7.0 * 60.0, 0.0, 3400.0, 2700.0).unwrap();
        assert!(later < 3400.0 && later > 2700.0);

        // late == evening reproduces the previous single-target behavior.
        for minutes in [19.5 * 60.0, 23.0 * 60.0, 2.0 * 60.0, 6.5 * 60.0] {
            let got =
                night_curve_kelvin(minutes, 19.0 * 60.0, 7.0 * 60.0, 60.0, 3400.0, 3400.0).unwrap();
            let expected =
                effective_kelvin(3400, night_factor(minutes, 19.0 * 60.0, 7.0 * 60.0, 60.0));
            assert!(
                (got - expected).abs() < 1e-6,
                "{minutes}: {got} vs {expected}"
            );
        }

        // start == end keeps the evening target all day.
        assert_eq!(
            night_curve_kelvin(12.0 * 60.0, 600.0, 600.0, 60.0, 3400.0, 2700.0),
            Some(3400.0)
        );
        // Transition covering half the night window stays continuous and reaches late temp.
        assert_eq!(
            night_curve_kelvin(
                19.5 * 60.0,
                19.0 * 60.0,
                20.0 * 60.0,
                9999.0,
                3400.0,
                2700.0
            ),
            Some(2700.0)
        );
    }

    #[test]
    fn kelvin_rgb_makes_lower_temperatures_warmer() {
        assert_eq!(kelvin_rgb(6500.0), [1.0, 1.0, 1.0]);
        let warm = kelvin_rgb(3400.0);
        let warmer = kelvin_rgb(2700.0);
        assert!((warm[0] - 1.0).abs() < 1e-9);
        assert!(warm[1] > 0.6 && warm[1] < 0.85, "{warm:?}");
        assert!(warm[2] > 0.4 && warm[2] < 0.65, "{warm:?}");
        assert!(warmer[1] < warm[1]);
        assert!(warmer[2] < warm[2]);
        assert!(kelvin_rgb(5000.0)[2] > warm[2]);
    }

    #[test]
    fn day_of_year_handles_leap_years_and_invalid_dates() {
        assert_eq!(day_of_year(2026, 1, 1), Some(1));
        assert_eq!(day_of_year(2026, 3, 1), Some(60));
        assert_eq!(day_of_year(2024, 3, 1), Some(61));
        assert_eq!(day_of_year(2026, 12, 31), Some(365));
        assert_eq!(day_of_year(2024, 12, 31), Some(366));
        assert_eq!(day_of_year(2026, 0, 1), None);
        assert_eq!(day_of_year(2026, 13, 1), None);
        assert_eq!(day_of_year(2026, 2, 29), None);
        assert_eq!(day_of_year(2024, 2, 29), Some(60));
    }

    #[test]
    fn sunrise_sunset_local_minutes_match_seoul_seasons() {
        let equinox = LocalDate {
            year: 2026,
            month: 3,
            day: 20,
        };
        let (rise, set) =
            sunrise_sunset_local_minutes(equinox, 37.5665, 126.978, 540).expect("equinox");
        assert!((385.0..=410.0).contains(&rise), "rise {rise}");
        assert!((1110.0..=1135.0).contains(&set), "set {set}");
        assert!(rise < set);

        let summer = LocalDate {
            year: 2026,
            month: 6,
            day: 21,
        };
        let (sr, ss) = sunrise_sunset_local_minutes(summer, 37.5665, 126.978, 540).expect("summer");
        assert!(ss - sr > 840.0, "summer day {} min", ss - sr);

        let winter = LocalDate {
            year: 2026,
            month: 12,
            day: 21,
        };
        let (wr, ws) = sunrise_sunset_local_minutes(winter, 37.5665, 126.978, 540).expect("winter");
        assert!(ws - wr < 600.0, "winter day {} min", ws - wr);
        assert!(ws - wr > 500.0);

        let (utc_r, utc_s) =
            sunrise_sunset_local_minutes(equinox, 37.5665, 126.978, 0).expect("utc");
        assert!(((rise - utc_r).rem_euclid(1440.0) - 540.0).abs() < 1e-6);
        assert!(((set - utc_s).rem_euclid(1440.0) - 540.0).abs() < 1e-6);

        let polar_summer = LocalDate {
            year: 2026,
            month: 6,
            day: 21,
        };
        assert_eq!(
            sunrise_sunset_local_minutes(polar_summer, 80.0, 0.0, 0),
            None
        );
        let polar_winter = LocalDate {
            year: 2026,
            month: 12,
            day: 21,
        };
        assert_eq!(
            sunrise_sunset_local_minutes(polar_winter, 80.0, 0.0, 0),
            None
        );
    }

    #[test]
    fn sunset_schedule_warms_at_night_and_falls_back_for_polar() {
        let date = LocalDate {
            year: 2026,
            month: 3,
            day: 20,
        };
        let cfg = NightColorConfig {
            enabled: true,
            schedule_mode: NightScheduleMode::SunsetSunrise,
            ..NightColorConfig::default()
        };
        assert_eq!(target_kelvin_for(&cfg, 12.0 * 60.0, date, 540), None);
        let night = target_kelvin_for(&cfg, 23.0 * 60.0, date, 540).expect("night");
        assert!(night < 3400.0 && night > 2700.0, "{night}");
        let early = target_kelvin_for(&cfg, 2.0 * 60.0, date, 540).expect("early morning");
        assert!(early < night, "early {early} vs night {night}");
        let quantized =
            quantized_target_kelvin_for(&cfg, 23.0 * 60.0, date, 540).expect("quantized night");
        assert!((2710..=3390).contains(&quantized), "{quantized}");

        let polar_cfg = NightColorConfig {
            enabled: true,
            schedule_mode: NightScheduleMode::SunsetSunrise,
            latitude: 85.0,
            longitude: 0.0,
            ..NightColorConfig::default()
        };
        let polar_summer = LocalDate {
            year: 2026,
            month: 6,
            day: 21,
        };
        assert_eq!(
            target_kelvin_for(&polar_cfg, 12.0 * 60.0, polar_summer, 0),
            None
        );
        // Polar day falls back to the fixed schedule (19:00-07:00).
        let fallback_evening = target_kelvin_for(&polar_cfg, 20.0 * 60.0, polar_summer, 0)
            .expect("fallback fixed evening");
        assert!((fallback_evening - 3400.0).abs() < 1e-6);
        let fallback_night = target_kelvin_for(&polar_cfg, 23.0 * 60.0, polar_summer, 0)
            .expect("fallback fixed night");
        assert!(
            fallback_night < 3400.0 && fallback_night > 2700.0,
            "{fallback_night}"
        );
    }

    #[test]
    fn partial_failure_retries_only_failed_monitor_and_stops_when_stable() {
        let mut controller = GammaController::default();
        let start = std::time::Instant::now();
        let day = gamma_ramp(DAY_KELVIN);
        let night = gamma_ramp(3400.);
        let mut writes = Vec::new();
        for t in [0, 1, 4, 5, 10, 60, 600] {
            let result = controller.sync(
                vec!["A".into(), "B".into()],
                start + std::time::Duration::from_secs(t),
                t == 60,
                |_| Some(night),
                |name| {
                    Some(if t == 0 || (name == "B" && t <= 5) {
                        day
                    } else {
                        night
                    })
                },
                |name, _| {
                    writes.push((t, name.to_owned()));
                    name == "A" || t >= 5
                },
            );
            assert_eq!(result.is_ok(), t >= 5);
        }
        assert_eq!(writes, [(0, "A".into()), (0, "B".into()), (5, "B".into())]);
        assert_eq!(
            controller.originals,
            vec![("A".into(), day), ("B".into(), day)]
        );
    }

    #[test]
    fn day_long_dual_monitor_reconnect_restores_originals() {
        let mut controller = GammaController::default();
        let start = std::time::Instant::now();
        let original = [gamma_ramp(6100.), gamma_ramp(6200.)];
        let night = [gamma_ramp(3200.), gamma_ramp(3700.)];
        let current = std::cell::RefCell::new(original);
        let mut writes = 0;
        for tick in 0..86400 {
            let ids = if (42000..50000).contains(&tick) {
                vec!["A".into()]
            } else {
                vec!["A".into(), "B".into()]
            };
            let index = |name: &str| usize::from(name == "B");
            controller
                .sync(
                    ids,
                    start + std::time::Duration::from_secs(tick),
                    false,
                    |id| (tick < 43200).then(|| night[index(id)]),
                    |id| Some(current.borrow()[index(id)]),
                    |id, ramp| {
                        writes += 1;
                        current.borrow_mut()[index(id)] = *ramp;
                        true
                    },
                )
                .unwrap();
        }
        assert_eq!(writes, 4);
        assert_eq!(current.into_inner(), original);
        assert!(!controller.is_active());
    }

    #[test]
    fn unreadable_monitor_is_not_overwritten() {
        let mut controller = GammaController::default();
        assert!(
            controller
                .sync(
                    vec!["A".into()],
                    std::time::Instant::now(),
                    false,
                    |_| Some(gamma_ramp(3400.)),
                    |_| None,
                    |_, _| panic!("unreadable")
                )
                .is_err()
        );
        assert!(!controller.is_active());
    }

    #[test]
    fn gamma_controller_starts_inactive() {
        let controller = GammaController::default();
        assert!(!controller.is_active());
        assert!(controller.failed.is_empty());
    }

    #[test]
    fn ramp_matches_allows_small_driver_rounding_only() {
        let expected = gamma_ramp(3400.0);
        assert!(ramp_matches(&expected, &expected, RAMP_TOLERANCE));
        let mut rounded = expected;
        rounded[128] = rounded[128].saturating_add(RAMP_TOLERANCE);
        assert!(ramp_matches(&rounded, &expected, RAMP_TOLERANCE));
        let mut drifted = expected;
        drifted[128] = drifted[128].saturating_add(RAMP_TOLERANCE + 1);
        assert!(!ramp_matches(&drifted, &expected, RAMP_TOLERANCE));
    }

    #[test]
    fn utf16_to_string_stops_at_nul() {
        let units = [
            0x005c, 0x005c, 0x002e, 0x005c, 0x0044, 0x0049, 0x0053, 0x0050, 0x004c, 0x0041, 0x0059,
            0x0031, 0, 0x0041,
        ];
        assert_eq!(utf16_to_string(&units), r"\\.\DISPLAY1");
    }

    #[test]
    fn kelvin_rgb_is_continuous_at_day_boundary() {
        let day = kelvin_rgb(6500.0);
        assert_eq!(day, [1.0, 1.0, 1.0]);
        let near = kelvin_rgb(6499.9);
        for i in 0..3 {
            assert!((day[i] - near[i]).abs() < 0.001, "{i}: {day:?} vs {near:?}");
        }
        assert_eq!(kelvin_rgb(8000.0), [1.0, 1.0, 1.0]);
    }

    #[test]
    fn kelvin_rgb_handles_low_bound_and_effective_kelvin_clamps_factor() {
        let lowest = kelvin_rgb(1000.0);
        assert_eq!(lowest[0], 1.0);
        assert_eq!(lowest[2], 0.0);
        assert!(lowest.iter().all(|c| (0.0..=1.0).contains(c)));
        assert_eq!(effective_kelvin(3400, -1.0), 6500.0);
        assert_eq!(effective_kelvin(3400, 2.0), 3400.0);
    }

    #[test]
    fn night_factor_handles_daytime_schedule_and_midpoint_symmetry() {
        assert_eq!(night_factor(8.0 * 60.0, 9.0 * 60.0, 17.0 * 60.0, 30.0), 0.0);
        assert_eq!(
            night_factor(12.0 * 60.0, 9.0 * 60.0, 17.0 * 60.0, 30.0),
            1.0
        );
        assert!(
            (night_factor(9.0 * 60.0 + 15.0, 9.0 * 60.0, 17.0 * 60.0, 30.0) - 0.5).abs() < 1e-9
        );
        assert_eq!(
            night_factor(18.0 * 60.0, 9.0 * 60.0, 17.0 * 60.0, 30.0),
            0.0
        );
        let a = night_factor(1.0 * 60.0, 22.0 * 60.0, 6.0 * 60.0, 240.0);
        let b = night_factor(3.0 * 60.0, 22.0 * 60.0, 6.0 * 60.0, 240.0);
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
        assert!((a - 0.84375).abs() < 1e-9, "{a}");
    }

    #[test]
    fn quantized_target_kelvin_steps_and_filters_neutral() {
        let cfg = NightColorConfig {
            enabled: true,
            ..NightColorConfig::default()
        };
        assert_eq!(quantized_target_kelvin(&cfg, 12.0 * 60.0), None);
        assert_eq!(quantized_target_kelvin(&cfg, 20.0 * 60.0), Some(3400));
        assert_eq!(quantized_target_kelvin(&cfg, 23.0 * 60.0), Some(3250));
        assert_eq!(quantized_target_kelvin(&cfg, 1.0 * 60.0), Some(3050));
        assert_eq!(quantized_target_kelvin(&cfg, 6.0 * 60.0), Some(2700));
        assert_eq!(quantized_target_kelvin(&cfg, 6.5 * 60.0), Some(4600));
        let start = 19.0 * 60.0;
        assert_eq!(quantized_target_kelvin(&cfg, start + 1.0 / 60.0), None);
        assert_eq!(quantized_target_kelvin(&cfg, 19.5 * 60.0), Some(4950));
        let disabled = NightColorConfig::default();
        assert_eq!(quantized_target_kelvin(&disabled, 23.0 * 60.0), None);
    }

    #[test]
    fn gamma_ramp_is_linear_for_day_and_warmer_channels_order_lower() {
        let day = gamma_ramp(6500.0);
        for i in 0..256 {
            let expected = (i * 257) as u16;
            assert_eq!(day[i], expected);
            assert_eq!(day[256 + i], expected);
            assert_eq!(day[512 + i], expected);
        }
        let ramp = gamma_ramp(3400.0);
        assert_eq!(ramp[0], 0);
        assert_eq!(ramp[256], 0);
        assert_eq!(ramp[512], 0);
        assert!(ramp[255] >= ramp[256 + 255]);
        assert!(ramp[256 + 255] >= ramp[512 + 255]);
        let blue = kelvin_rgb(3400.0)[2];
        assert_eq!(ramp[512 + 255], (65535.0 * blue).round() as u16);
        for i in 1..256 {
            assert!(ramp[i] >= ramp[i - 1]);
            assert!(ramp[256 + i] >= ramp[256 + i - 1]);
            assert!(ramp[512 + i] >= ramp[512 + i - 1]);
        }
    }
}
