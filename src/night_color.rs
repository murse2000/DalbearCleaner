//! Scheduled warm color temperature (night light) using display gamma ramps.

use crate::config::NightColorConfig;
use std::ffi::c_void;
use std::mem::size_of;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, EnumDisplayMonitors, GetDC, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFOEXW, ReleaseDC,
};
use windows::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};
use windows::core::{BOOL, PCWSTR, w};

pub const DAY_KELVIN: f64 = 6500.0;
pub const GAMMA_RAMP_LEN: usize = 768;
pub type GammaRamp = [u16; GAMMA_RAMP_LEN];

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

/// Kelvin to apply right now, or `None` when neutral (disabled or daytime).
pub fn target_kelvin(cfg: &NightColorConfig, now_minutes: f64) -> Option<f64> {
    if !cfg.enabled {
        return None;
    }
    let factor = night_factor(
        now_minutes,
        cfg.start_minute as f64,
        cfg.end_minute as f64,
        cfg.transition_minutes as f64,
    );
    if factor <= 0.0 {
        None
    } else {
        Some(effective_kelvin(cfg.night_kelvin, factor))
    }
}

/// Kelvin to apply right now quantized to 10K steps, or `None` when neutral.
pub fn quantized_target_kelvin(cfg: &NightColorConfig, now_minutes: f64) -> Option<u32> {
    target_kelvin(cfg, now_minutes)
        .map(|kelvin| ((kelvin / 10.0).round() * 10.0).clamp(0.0, DAY_KELVIN) as u32)
        .filter(|&kelvin| kelvin < DAY_KELVIN as u32)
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

/// Owns the original display ramps captured on first use so they can be restored.
#[derive(Default)]
pub struct GammaController {
    originals: Vec<(String, Option<GammaRamp>)>,
    active: bool,
}

impl GammaController {
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Apply the color temperature gamma ramp to every attached display.
    pub fn apply_kelvin(&mut self, kelvin: f64) -> Result<(), String> {
        let ramp = gamma_ramp(kelvin);
        let mut applied = 0usize;
        for device in monitor_devices() {
            let known = self.originals.iter().any(|(name, _)| *name == device);
            let Some((original, ok)) = with_monitor_dc(&device, |dc| {
                let original = if known { None } else { get_device_ramp(dc) };
                let ok = set_device_ramp(dc, &ramp);
                (original, ok)
            }) else {
                continue;
            };
            if ok {
                applied += 1;
                if !known {
                    self.originals.push((device, original));
                }
            }
        }
        if applied == 0 {
            return Err("지원되는 디스플레이에 감마 램프를 적용하지 못했습니다".to_string());
        }
        self.active = true;
        Ok(())
    }

    /// Restore only displays that this controller modified to their captured ramp.
    pub fn restore(&mut self) {
        if !self.active && self.originals.is_empty() {
            return;
        }
        let present = monitor_devices();
        let neutral = gamma_ramp(DAY_KELVIN);
        let entries = std::mem::take(&mut self.originals);
        let mut remaining = Vec::new();
        for (device, original) in entries {
            if !present.contains(&device) {
                continue;
            }
            let ramp = original.unwrap_or(neutral);
            let ok = with_monitor_dc(&device, |dc| set_device_ramp(dc, &ramp)).unwrap_or(false);
            if !ok {
                remaining.push((device, original));
            }
        }
        self.active = !remaining.is_empty();
        self.originals = remaining;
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
        assert!((night - 3400.0).abs() < 1e-6);
        let disabled = NightColorConfig::default();
        assert_eq!(target_kelvin(&disabled, 23.0 * 60.0), None);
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
    fn gamma_controller_starts_inactive() {
        let controller = GammaController::default();
        assert!(!controller.is_active());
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
        assert_eq!(quantized_target_kelvin(&cfg, 23.0 * 60.0), Some(3400));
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
