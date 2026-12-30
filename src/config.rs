//! Persistent settings (`%LOCALAPPDATA%\DalbearCleaner\config.json`).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const PERCENT_OPTIONS: [u32; 13] = [30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90];
pub const INTERVAL_OPTIONS: [u32; 7] = [5, 10, 20, 30, 40, 50, 60];
pub const CACHE_MIN_OPTIONS: [u32; 4] = [512, 1024, 2048, 4096];
pub const FREE_MAX_OPTIONS: [u32; 5] = [1024, 2048, 4096, 8192, 16384];
pub const NIGHT_KELVIN_OPTIONS: [u32; 5] = [2700, 3000, 3400, 4000, 5000];
pub const LATE_NIGHT_KELVIN_OPTIONS: [u32; 7] = [2200, 2400, 2700, 3000, 3400, 4000, 5000];
pub const NIGHT_TRANSITION_OPTIONS: [u32; 6] = [0, 15, 30, 60, 90, 120];
pub const NIGHT_HOUR_OPTIONS: [u32; 24] = [
    0, 60, 120, 180, 240, 300, 360, 420, 480, 540, 600, 660, 720, 780, 840, 900, 960, 1020, 1080,
    1140, 1200, 1260, 1320, 1380,
];
pub const KEEP_AWAKE_DURATION_OPTIONS: [u32; 7] = [0, 15, 30, 60, 120, 240, 480];
pub const CLIPBOARD_RETENTION_OPTIONS: [u32; 4] = [7, 30, 90, 0];
pub const CLIPBOARD_MAX_ITEMS_OPTIONS: [u32; 5] = [200, 500, 1000, 3000, 10000];
pub const CLIPBOARD_IMAGE_MB_OPTIONS: [u32; 4] = [1, 2, 4, 8];
pub const CLIPBOARD_IMAGE_COUNT_OPTIONS: [u32; 4] = [20, 50, 100, 200];
pub const MAX_EXCLUDED_APPS: usize = 50;
pub const MAX_SENSITIVE_WORDS: usize = 50;
pub const MAX_SENSITIVE_WORD_CHARS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub compact: bool,
    pub numeric_tray: bool,
    pub smart: crate::smart::Options,
    pub auto_clean: AutoCleanConfig,
    pub targets: TargetConfig,
    pub general: GeneralConfig,
    pub night_color: NightColorConfig,
    pub keep_awake: KeepAwakeConfig,
    pub clipboard: ClipboardConfig,
    pub hotkeys: HotkeysConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoCleanConfig {
    pub physical_percent_enabled: bool,
    pub physical_percent: u32,
    pub pagefile_percent_enabled: bool,
    pub pagefile_percent: u32,
    pub working_set_percent_enabled: bool,
    pub working_set_percent: u32,
    pub interval_enabled: bool,
    pub interval_minutes: u32,
    pub cache_purge_enabled: bool,
    pub cache_min_mb: u32,
    pub free_max_mb: u32,
    pub skip_fullscreen: bool,
}

impl Default for AutoCleanConfig {
    fn default() -> Self {
        Self {
            physical_percent_enabled: false,
            physical_percent: 90,
            pagefile_percent_enabled: false,
            pagefile_percent: 90,
            working_set_percent_enabled: false,
            working_set_percent: 90,
            interval_enabled: false,
            interval_minutes: 30,
            cache_purge_enabled: false,
            cache_min_mb: 1024,
            free_max_mb: 4096,
            skip_fullscreen: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetConfig {
    pub file_cache: bool,
    pub working_set: bool,
    pub standby_low_priority: bool,
    pub registry_cache: bool,
    pub combine_memory: bool,
    pub standby_list: bool,
    pub modified_page_list: bool,
}

impl Default for TargetConfig {
    fn default() -> Self {
        Self {
            file_cache: true,
            working_set: true,
            standby_low_priority: true,
            registry_cache: true,
            combine_memory: true,
            standby_list: false,
            modified_page_list: false,
        }
    }
}

impl TargetConfig {
    pub fn any_enabled(&self) -> bool {
        self.file_cache
            || self.working_set
            || self.standby_low_priority
            || self.registry_cache
            || self.combine_memory
            || self.standby_list
            || self.modified_page_list
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayClickAction {
    #[default]
    Clean,
    OpenWindow,
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "GeneralConfigRaw")]
pub struct GeneralConfig {
    pub run_at_startup: bool,
    pub auto_check_updates: bool,
    pub hotkey_enabled: bool,
    pub tray_click_action: TrayClickAction,
    pub theme: ThemeMode,
}

#[derive(Deserialize)]
#[serde(default)]
struct GeneralConfigRaw {
    run_at_startup: bool,
    clean_on_tray_click: Option<bool>,
    auto_check_updates: bool,
    hotkey_enabled: bool,
    tray_click_action: Option<TrayClickAction>,
    theme: Option<ThemeMode>,
}

impl Default for GeneralConfigRaw {
    fn default() -> Self {
        Self {
            run_at_startup: false,
            clean_on_tray_click: None,
            auto_check_updates: true,
            hotkey_enabled: false,
            tray_click_action: None,
            theme: None,
        }
    }
}

impl From<GeneralConfigRaw> for GeneralConfig {
    fn from(raw: GeneralConfigRaw) -> Self {
        let tray_click_action = raw.tray_click_action.unwrap_or({
            if raw.clean_on_tray_click == Some(false) {
                TrayClickAction::OpenWindow
            } else {
                TrayClickAction::Clean
            }
        });
        Self {
            run_at_startup: raw.run_at_startup,
            auto_check_updates: raw.auto_check_updates,
            hotkey_enabled: raw.hotkey_enabled,
            tray_click_action,
            theme: raw.theme.unwrap_or_default(),
        }
    }
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            run_at_startup: false,
            auto_check_updates: true,
            hotkey_enabled: false,
            tray_click_action: TrayClickAction::Clean,
            theme: ThemeMode::System,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NightScheduleMode {
    #[default]
    Fixed,
    SunsetSunrise,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NightColorConfig {
    pub enabled: bool,
    pub schedule_mode: NightScheduleMode,
    pub night_kelvin: u32,
    pub late_night_kelvin: u32,
    pub start_minute: u32,
    pub end_minute: u32,
    pub transition_minutes: u32,
    pub latitude: f64,
    pub longitude: f64,
    pub pause_in_fullscreen: bool,
    pub pause_hotkey_enabled: bool,
}

impl Default for NightColorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            schedule_mode: NightScheduleMode::Fixed,
            night_kelvin: 3400,
            late_night_kelvin: 2700,
            start_minute: 19 * 60,
            end_minute: 7 * 60,
            transition_minutes: 60,
            latitude: 37.5665,
            longitude: 126.978,
            pause_in_fullscreen: true,
            pause_hotkey_enabled: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeepAwakeConfig {
    pub enabled: bool,
    pub keep_display_on: bool,
    pub duration_minutes: u32,
    pub disable_on_battery: bool,
}

impl Default for KeepAwakeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            keep_display_on: false,
            duration_minutes: 0,
            disable_on_battery: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub retention_days: u32,
    pub max_items: u32,
    pub open_hotkey_enabled: bool,
    pub pause_hotkey_enabled: bool,
    pub mask_financial: bool,
    pub mask_sensitive: bool,
    pub image_max_mb: u32,
    pub image_max_items: u32,
    pub excluded_apps: Vec<String>,
    pub sensitive_words: Vec<String>,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            retention_days: 90,
            max_items: 1000,
            open_hotkey_enabled: false,
            pause_hotkey_enabled: false,
            mask_financial: false,
            mask_sensitive: false,
            image_max_mb: 4,
            image_max_items: 100,
            excluded_apps: Vec::new(),
            sensitive_words: Vec::new(),
        }
    }
}

/// Normalize custom always-masked words: split on lines/commas/semicolons,
/// trim, cap length/count and de-duplicate case-insensitively.
pub fn normalize_sensitive_words(words: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in words {
        for line in raw.lines() {
            for part in line.split([',', ';']) {
                let trimmed = part.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let word: String = trimmed.chars().take(MAX_SENSITIVE_WORD_CHARS).collect();
                let word = word.trim().to_string();
                if word.is_empty()
                    || out
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(&word))
                {
                    continue;
                }
                out.push(word);
                if out.len() >= MAX_SENSITIVE_WORDS {
                    return out;
                }
            }
        }
    }
    out
}

pub fn parse_sensitive_words_text(text: &str) -> Vec<String> {
    normalize_sensitive_words(&[text.to_string()])
}

/// Normalize process names: lowercase base name, `.exe` when no extension,
/// de-duplicated and capped at `MAX_EXCLUDED_APPS`.
pub fn normalize_excluded_apps(apps: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in apps {
        for line in raw.lines() {
            for part in line.split([';', ',']) {
                let trimmed = part.trim().trim_matches('"').trim();
                if trimmed.is_empty() {
                    continue;
                }
                let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed);
                let mut name = base.to_ascii_lowercase();
                if name.is_empty() {
                    continue;
                }
                if !name.contains('.') {
                    name.push_str(".exe");
                }
                if name.len() > 64 || name.ends_with('.') {
                    continue;
                }
                if !out.contains(&name) {
                    out.push(name);
                }
                if out.len() >= MAX_EXCLUDED_APPS {
                    return out;
                }
            }
        }
    }
    out
}

pub fn parse_excluded_apps_text(text: &str) -> Vec<String> {
    normalize_excluded_apps(&[text.to_string()])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: u32,
}

pub const DEFAULT_CLEAN_HOTKEY: HotkeyChord = HotkeyChord {
    ctrl: true,
    alt: true,
    shift: false,
    win: false,
    key: b'M' as u32,
};

pub const DEFAULT_CLIPBOARD_HOTKEY: HotkeyChord = HotkeyChord {
    ctrl: true,
    alt: true,
    shift: false,
    win: false,
    key: b'V' as u32,
};

pub const DEFAULT_CLIPBOARD_PAUSE_HOTKEY: HotkeyChord = HotkeyChord {
    ctrl: true,
    alt: true,
    shift: false,
    win: false,
    key: b'P' as u32,
};

pub const DEFAULT_NIGHT_PAUSE_HOTKEY: HotkeyChord = HotkeyChord {
    ctrl: true,
    alt: true,
    shift: false,
    win: false,
    key: b'N' as u32,
};

impl Default for HotkeyChord {
    fn default() -> Self {
        DEFAULT_CLEAN_HOTKEY
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeysConfig {
    pub clean: HotkeyChord,
    pub clipboard: HotkeyChord,
    pub clipboard_pause: HotkeyChord,
    pub night_pause: HotkeyChord,
}

impl Default for HotkeysConfig {
    fn default() -> Self {
        Self {
            clean: DEFAULT_CLEAN_HOTKEY,
            clipboard: DEFAULT_CLIPBOARD_HOTKEY,
            clipboard_pause: DEFAULT_CLIPBOARD_PAUSE_HOTKEY,
            night_pause: DEFAULT_NIGHT_PAUSE_HOTKEY,
        }
    }
}

pub fn hotkey_key_name(key: u32) -> Option<String> {
    match key {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(key).map(|c| c.to_string()),
        0x70..=0x7B => Some(format!("F{}", key - 0x70 + 1)),
        _ => None,
    }
}

impl HotkeyChord {
    /// Ctrl, Alt or Win is required; Shift alone is rejected.
    pub fn has_primary_modifier(&self) -> bool {
        self.ctrl || self.alt || self.win
    }

    pub fn is_valid(&self) -> bool {
        self.has_primary_modifier() && hotkey_key_name(self.key).is_some()
    }

    pub fn label(&self) -> String {
        let mut text = String::new();
        for (enabled, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if enabled {
                if !text.is_empty() {
                    text.push('+');
                }
                text.push_str(name);
            }
        }
        let key = hotkey_key_name(self.key).unwrap_or_else(|| "?".to_string());
        if !text.is_empty() {
            text.push('+');
        }
        text.push_str(&key);
        text
    }
}

impl Config {
    /// Clamp numeric fields to the values offered by the UI.
    pub fn normalize(&mut self) {
        self.smart.normalize();
        let a = &mut self.auto_clean;
        a.physical_percent = snap(a.physical_percent, &PERCENT_OPTIONS, 90);
        a.pagefile_percent = snap(a.pagefile_percent, &PERCENT_OPTIONS, 90);
        a.working_set_percent = snap(a.working_set_percent, &PERCENT_OPTIONS, 90);
        a.interval_minutes = snap(a.interval_minutes, &INTERVAL_OPTIONS, 30);
        a.cache_min_mb = snap(a.cache_min_mb, &CACHE_MIN_OPTIONS, 1024);
        a.free_max_mb = snap(a.free_max_mb, &FREE_MAX_OPTIONS, 4096);
        let n = &mut self.night_color;
        n.night_kelvin = snap(n.night_kelvin, &NIGHT_KELVIN_OPTIONS, 3400);
        n.late_night_kelvin = snap(n.late_night_kelvin, &LATE_NIGHT_KELVIN_OPTIONS, 2700);
        n.start_minute = snap(n.start_minute, &NIGHT_HOUR_OPTIONS, 19 * 60);
        n.end_minute = snap(n.end_minute, &NIGHT_HOUR_OPTIONS, 7 * 60);
        n.transition_minutes = snap(n.transition_minutes, &NIGHT_TRANSITION_OPTIONS, 60);
        n.latitude = sanitize_coordinate(n.latitude, -90.0, 90.0, 37.5665);
        n.longitude = sanitize_coordinate(n.longitude, -180.0, 180.0, 126.978);
        self.keep_awake.duration_minutes = snap(
            self.keep_awake.duration_minutes,
            &KEEP_AWAKE_DURATION_OPTIONS,
            0,
        );
        self.clipboard.retention_days = snap(
            self.clipboard.retention_days,
            &CLIPBOARD_RETENTION_OPTIONS,
            90,
        );
        self.clipboard.max_items =
            snap(self.clipboard.max_items, &CLIPBOARD_MAX_ITEMS_OPTIONS, 1000);
        self.clipboard.image_max_mb =
            snap(self.clipboard.image_max_mb, &CLIPBOARD_IMAGE_MB_OPTIONS, 4);
        self.clipboard.image_max_items = snap(
            self.clipboard.image_max_items,
            &CLIPBOARD_IMAGE_COUNT_OPTIONS,
            100,
        );
        self.clipboard.excluded_apps = normalize_excluded_apps(&self.clipboard.excluded_apps);
        self.clipboard.sensitive_words = normalize_sensitive_words(&self.clipboard.sensitive_words);
        let h = &mut self.hotkeys;
        if !h.clean.is_valid() {
            h.clean = DEFAULT_CLEAN_HOTKEY;
        }
        if !h.clipboard.is_valid() {
            h.clipboard = DEFAULT_CLIPBOARD_HOTKEY;
        }
        if !h.clipboard_pause.is_valid() {
            h.clipboard_pause = DEFAULT_CLIPBOARD_PAUSE_HOTKEY;
        }
        if !h.night_pause.is_valid() {
            h.night_pause = DEFAULT_NIGHT_PAUSE_HOTKEY;
        }
        let chords = [h.clean, h.clipboard, h.clipboard_pause, h.night_pause];
        let duplicate = chords
            .iter()
            .enumerate()
            .any(|(i, a)| chords.iter().skip(i + 1).any(|b| a == b));
        if duplicate {
            *h = HotkeysConfig::default();
        }
    }
}

fn sanitize_coordinate(value: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

fn snap(value: u32, allowed: &[u32], fallback: u32) -> u32 {
    if allowed.contains(&value) {
        return value;
    }
    if allowed.is_empty() {
        return fallback;
    }
    allowed
        .iter()
        .copied()
        .min_by_key(|&v| (v as i64 - value as i64).abs())
        .unwrap_or(fallback)
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("DalbearCleaner")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load() -> Config {
    load_from(&config_path())
}

pub fn load_from(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<Config>(&text) {
            Ok(mut cfg) => {
                cfg.normalize();
                cfg
            }
            Err(_) => Config::default(),
        },
        Err(_) => Config::default(),
    }
}

pub fn save(cfg: &Config) -> Result<(), String> {
    save_to(&config_path(), cfg)
}

pub fn save_to(path: &Path, cfg: &Config) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("설정 폴더 생성 실패: {e}"))?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("설정 직렬화 실패: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("설정 파일 쓰기 실패: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("설정 파일 교체 실패: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_plan() {
        let c = Config::default();
        assert!(!c.auto_clean.physical_percent_enabled);
        assert_eq!(c.auto_clean.physical_percent, 90);
        assert!(!c.auto_clean.pagefile_percent_enabled);
        assert!(!c.auto_clean.working_set_percent_enabled);
        assert!(!c.auto_clean.interval_enabled);
        assert_eq!(c.auto_clean.interval_minutes, 30);
        assert!(!c.auto_clean.cache_purge_enabled);
        assert_eq!(c.auto_clean.cache_min_mb, 1024);
        assert_eq!(c.auto_clean.free_max_mb, 4096);
        assert!(c.auto_clean.skip_fullscreen);

        assert!(c.targets.file_cache);
        assert!(c.targets.working_set);
        assert!(c.targets.standby_low_priority);
        assert!(c.targets.registry_cache);
        assert!(c.targets.combine_memory);
        assert!(!c.targets.standby_list);
        assert!(!c.targets.modified_page_list);
        assert!(c.targets.any_enabled());

        assert!(!c.general.run_at_startup);
        assert_eq!(c.general.tray_click_action, TrayClickAction::Clean);
        assert!(c.general.auto_check_updates);
        assert!(!c.general.hotkey_enabled);
    }

    #[test]
    fn partial_general_defaults_hotkey_to_false() {
        let cfg: Config =
            serde_json::from_str(r#"{"general":{"auto_check_updates":false}}"#).unwrap();
        assert!(!cfg.general.hotkey_enabled);
        assert!(!cfg.general.auto_check_updates);
    }

    #[test]
    fn tray_click_action_defaults_and_migrates_legacy_bool() {
        assert_eq!(
            Config::default().general.tray_click_action,
            TrayClickAction::Clean
        );
        let legacy_false: Config =
            serde_json::from_str(r#"{"general":{"clean_on_tray_click":false}}"#).unwrap();
        assert_eq!(
            legacy_false.general.tray_click_action,
            TrayClickAction::OpenWindow
        );
        let legacy_true: Config =
            serde_json::from_str(r#"{"general":{"clean_on_tray_click":true}}"#).unwrap();
        assert_eq!(
            legacy_true.general.tray_click_action,
            TrayClickAction::Clean
        );
        let new_none: Config =
            serde_json::from_str(r#"{"general":{"tray_click_action":"nothing"}}"#).unwrap();
        assert_eq!(new_none.general.tray_click_action, TrayClickAction::Nothing);
        let both: Config = serde_json::from_str(
            r#"{"general":{"clean_on_tray_click":false,"tray_click_action":"clean"}}"#,
        )
        .unwrap();
        assert_eq!(both.general.tray_click_action, TrayClickAction::Clean);
        let mut roundtrip = Config::default();
        roundtrip.general.tray_click_action = TrayClickAction::Nothing;
        let text = serde_json::to_string(&roundtrip).unwrap();
        assert!(!text.contains("clean_on_tray_click"));
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), roundtrip);
    }

    #[test]
    fn json_roundtrip_and_partial_file() {
        let mut c = Config::default();
        c.auto_clean.physical_percent_enabled = true;
        c.targets.standby_list = true;
        c.general.tray_click_action = TrayClickAction::OpenWindow;
        c.night_color.enabled = true;
        c.night_color.night_kelvin = 2700;
        c.night_color.late_night_kelvin = 2200;
        let text = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(c, back);

        // Missing fields fall back to defaults, unknown fields are ignored.
        let partial: Config =
            serde_json::from_str(r#"{"general":{"tray_click_action":"nothing"},"mystery":1}"#)
                .unwrap();
        assert_eq!(partial.general.tray_click_action, TrayClickAction::Nothing);
        assert!(partial.targets.working_set);
        assert!(partial.general.auto_check_updates);
    }

    #[test]
    fn normalize_snaps_out_of_range_values() {
        let mut c = Config::default();
        c.auto_clean.physical_percent = 5;
        c.auto_clean.pagefile_percent = 200;
        c.auto_clean.working_set_percent = 83;
        c.auto_clean.interval_minutes = 33;
        c.auto_clean.cache_min_mb = 700;
        c.auto_clean.free_max_mb = 5000;
        c.normalize();
        assert_eq!(c.auto_clean.physical_percent, 30);
        assert_eq!(c.auto_clean.pagefile_percent, 90);
        assert_eq!(c.auto_clean.working_set_percent, 85);
        assert_eq!(c.auto_clean.interval_minutes, 30);
        assert_eq!(c.auto_clean.cache_min_mb, 512);
        assert_eq!(c.auto_clean.free_max_mb, 4096);
    }

    #[test]
    fn night_color_defaults_and_partial_json() {
        let c = Config::default();
        assert!(!c.night_color.enabled);
        assert_eq!(c.night_color.night_kelvin, 3400);
        assert_eq!(c.night_color.late_night_kelvin, 2700);
        assert_eq!(c.night_color.start_minute, 19 * 60);
        assert_eq!(c.night_color.end_minute, 7 * 60);
        assert_eq!(c.night_color.transition_minutes, 60);
        assert_eq!(c.night_color.schedule_mode, NightScheduleMode::Fixed);
        assert_eq!(c.night_color.latitude, 37.5665);
        assert_eq!(c.night_color.longitude, 126.978);
        assert!(c.night_color.pause_in_fullscreen);
        assert!(!c.night_color.pause_hotkey_enabled);

        let partial: Config =
            serde_json::from_str(r#"{"general":{"auto_check_updates":false}}"#).unwrap();
        assert_eq!(partial.night_color, NightColorConfig::default());
        assert_eq!(NIGHT_KELVIN_OPTIONS, [2700, 3000, 3400, 4000, 5000]);
        assert_eq!(
            LATE_NIGHT_KELVIN_OPTIONS,
            [2200, 2400, 2700, 3000, 3400, 4000, 5000]
        );
        assert_eq!(NIGHT_TRANSITION_OPTIONS, [0, 15, 30, 60, 90, 120]);
        assert_eq!(NIGHT_HOUR_OPTIONS.len(), 24);
        assert_eq!(NIGHT_HOUR_OPTIONS[0], 0);
        assert_eq!(NIGHT_HOUR_OPTIONS[23], 23 * 60);
    }

    #[test]
    fn night_color_normalize_snaps_values_to_ui_options() {
        let mut c = Config::default();
        c.night_color.night_kelvin = 3333;
        c.night_color.late_night_kelvin = 2600;
        c.night_color.start_minute = 1130;
        c.night_color.end_minute = 410;
        c.night_color.transition_minutes = 50;
        c.normalize();
        assert_eq!(c.night_color.night_kelvin, 3400);
        assert_eq!(c.night_color.late_night_kelvin, 2700);
        assert_eq!(c.night_color.start_minute, 1140);
        assert_eq!(c.night_color.end_minute, 420);
        assert_eq!(c.night_color.transition_minutes, 60);
    }

    #[test]
    fn night_color_sunset_mode_roundtrips_clamps_and_defaults() {
        let mut c = Config::default();
        c.night_color.schedule_mode = NightScheduleMode::SunsetSunrise;
        c.night_color.late_night_kelvin = 2400;
        c.night_color.latitude = 123.4;
        c.night_color.longitude = -999.0;
        c.normalize();
        assert_eq!(
            c.night_color.schedule_mode,
            NightScheduleMode::SunsetSunrise
        );
        assert_eq!(c.night_color.latitude, 90.0);
        assert_eq!(c.night_color.longitude, -180.0);

        let text = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(c, back);

        let partial: Config = serde_json::from_str(r#"{"night_color":{"enabled":true}}"#).unwrap();
        assert!(partial.night_color.enabled);
        assert_eq!(partial.night_color.schedule_mode, NightScheduleMode::Fixed);
        assert_eq!(partial.night_color.late_night_kelvin, 2700);
        assert_eq!(partial.night_color.latitude, 37.5665);
        assert_eq!(partial.night_color.longitude, 126.978);

        let mut bad = Config::default();
        bad.night_color.latitude = f64::NAN;
        bad.night_color.longitude = f64::INFINITY;
        bad.normalize();
        assert_eq!(bad.night_color.latitude, 37.5665);
        assert_eq!(bad.night_color.longitude, 126.978);
    }

    #[test]
    fn keep_awake_defaults_roundtrip_and_normalize() {
        let c = Config::default();
        assert!(!c.keep_awake.enabled);
        assert!(!c.keep_awake.keep_display_on);
        assert_eq!(c.keep_awake.duration_minutes, 0);
        assert!(c.keep_awake.disable_on_battery);
        assert_eq!(KEEP_AWAKE_DURATION_OPTIONS, [0, 15, 30, 60, 120, 240, 480]);
        assert_eq!(CLIPBOARD_IMAGE_MB_OPTIONS, [1, 2, 4, 8]);
        assert_eq!(CLIPBOARD_IMAGE_COUNT_OPTIONS, [20, 50, 100, 200]);
        assert_eq!(Config::default().clipboard.image_max_mb, 4);
        assert_eq!(Config::default().clipboard.image_max_items, 100);

        let partial: Config =
            serde_json::from_str(r#"{"general":{"auto_check_updates":false}}"#).unwrap();
        assert_eq!(partial.keep_awake, KeepAwakeConfig::default());

        let mut custom = Config::default();
        custom.keep_awake.enabled = true;
        custom.keep_awake.keep_display_on = true;
        custom.keep_awake.duration_minutes = 55;
        custom.keep_awake.disable_on_battery = false;
        custom.normalize();
        assert_eq!(custom.keep_awake.duration_minutes, 60);
        let text = serde_json::to_string(&custom).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), custom);
    }

    #[test]
    fn clipboard_defaults_roundtrip_and_normalize() {
        let c = Config::default();
        assert!(!c.clipboard.enabled);
        assert_eq!(c.clipboard.retention_days, 90);
        assert_eq!(c.clipboard.max_items, 1000);
        assert!(!c.clipboard.open_hotkey_enabled);
        assert_eq!(CLIPBOARD_RETENTION_OPTIONS, [7, 30, 90, 0]);
        assert_eq!(CLIPBOARD_MAX_ITEMS_OPTIONS, [200, 500, 1000, 3000, 10000]);

        let partial: Config =
            serde_json::from_str(r#"{"general":{"auto_check_updates":false}}"#).unwrap();
        assert_eq!(partial.clipboard, ClipboardConfig::default());

        let mut custom = Config::default();
        custom.clipboard.enabled = true;
        custom.clipboard.retention_days = 31;
        custom.clipboard.max_items = 2500;
        custom.clipboard.open_hotkey_enabled = true;
        custom.normalize();
        assert_eq!(custom.clipboard.retention_days, 30);
        assert_eq!(custom.clipboard.max_items, 3000);
        let text = serde_json::to_string(&custom).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), custom);
    }

    #[test]
    fn hotkeys_default_label_and_normalize() {
        let c = Config::default();
        assert_eq!(c.hotkeys, HotkeysConfig::default());
        assert_eq!(c.hotkeys.clean, DEFAULT_CLEAN_HOTKEY);
        assert_eq!(c.hotkeys.clipboard, DEFAULT_CLIPBOARD_HOTKEY);
        assert_eq!(c.hotkeys.clean.label(), "Ctrl+Alt+M");
        assert_eq!(c.hotkeys.clipboard.label(), "Ctrl+Alt+V");
        assert_eq!(c.hotkeys.clipboard_pause.label(), "Ctrl+Alt+P");
        assert_eq!(c.hotkeys.night_pause.label(), "Ctrl+Alt+N");
        assert!(!c.clipboard.pause_hotkey_enabled);
        assert!(c.night_color.pause_in_fullscreen);
        assert!(!c.night_color.pause_hotkey_enabled);
        assert_eq!(
            HotkeyChord {
                ctrl: true,
                alt: false,
                shift: true,
                win: false,
                key: 0x70
            }
            .label(),
            "Ctrl+Shift+F1"
        );
        assert_eq!(
            HotkeyChord {
                ctrl: false,
                alt: false,
                shift: false,
                win: true,
                key: b'7' as u32
            }
            .label(),
            "Win+7"
        );

        let partial: Config =
            serde_json::from_str(r#"{"general":{"auto_check_updates":false}}"#).unwrap();
        assert_eq!(partial.hotkeys, HotkeysConfig::default());

        let mut custom = Config::default();
        custom.hotkeys.clean = HotkeyChord {
            ctrl: true,
            alt: false,
            shift: true,
            win: false,
            key: 0x7B, // F12
        };
        let text = serde_json::to_string(&custom).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), custom);

        // Invalid modifiers/key and duplicate chords fall back to defaults.
        let mut invalid = Config::default();
        invalid.hotkeys.clean = HotkeyChord {
            ctrl: false,
            alt: false,
            shift: true,
            win: false,
            key: b'K' as u32,
        };
        invalid.hotkeys.clipboard = HotkeyChord {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: 0x20, // Space is not in the supported key set
        };
        invalid.normalize();
        assert_eq!(invalid.hotkeys, HotkeysConfig::default());

        let mut duplicate = Config::default();
        duplicate.hotkeys.clipboard = DEFAULT_CLEAN_HOTKEY;
        duplicate.normalize();
        assert_eq!(duplicate.hotkeys, HotkeysConfig::default());

        let mut duplicate_night = Config::default();
        duplicate_night.hotkeys.night_pause = DEFAULT_CLIPBOARD_PAUSE_HOTKEY;
        duplicate_night.normalize();
        assert_eq!(duplicate_night.hotkeys, HotkeysConfig::default());
    }

    #[test]
    fn theme_mode_defaults_roundtrips_and_migrates() {
        let c = Config::default();
        assert_eq!(c.general.theme, ThemeMode::System);
        let partial: Config =
            serde_json::from_str(r#"{"general":{"auto_check_updates":false}}"#).unwrap();
        assert_eq!(partial.general.theme, ThemeMode::System);
        let dark: Config = serde_json::from_str(r#"{"general":{"theme":"dark"}}"#).unwrap();
        assert_eq!(dark.general.theme, ThemeMode::Dark);
        let light: Config = serde_json::from_str(r#"{"general":{"theme":"light"}}"#).unwrap();
        assert_eq!(light.general.theme, ThemeMode::Light);
        let mut custom = Config::default();
        custom.general.theme = ThemeMode::Dark;
        let text = serde_json::to_string(&custom).unwrap();
        assert!(text.contains("\"theme\":\"dark\""));
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), custom);
    }

    #[test]
    fn excluded_apps_normalize_and_parse() {
        let apps = normalize_excluded_apps(&[
            "C:\\Program Files\\Bank\\BankApp.EXE".to_string(),
            "Chrome; chrome\n iexplore.exe, chrome.exe".to_string(),
            "\"KakaoTalk\"".to_string(),
            "  ".to_string(),
        ]);
        assert_eq!(
            apps,
            vec![
                "bankapp.exe".to_string(),
                "chrome.exe".to_string(),
                "iexplore.exe".to_string(),
                "kakaotalk.exe".to_string()
            ]
        );
        assert_eq!(
            parse_excluded_apps_text("IEXPLORE\r\nchrome\r\n"),
            vec!["iexplore.exe".to_string(), "chrome.exe".to_string()]
        );
        let many: Vec<String> = (0..80).map(|i| format!("app{i}.exe")).collect();
        assert_eq!(normalize_excluded_apps(&many).len(), MAX_EXCLUDED_APPS);

        let mut c = Config::default();
        c.clipboard.excluded_apps = vec!["BankApp".to_string()];
        c.clipboard.mask_financial = true;
        c.normalize();
        assert_eq!(c.clipboard.excluded_apps, vec!["bankapp.exe".to_string()]);
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), c);

        let partial: Config = serde_json::from_str(r#"{"clipboard":{"enabled":true}}"#).unwrap();
        assert!(partial.clipboard.excluded_apps.is_empty());
        assert!(!partial.clipboard.mask_financial);
    }

    #[test]
    fn sensitive_words_normalize_and_parse() {
        let words = normalize_sensitive_words(&[
            "비밀, Secret\nsecret;  프로젝트X ".to_string(),
            " ".to_string(),
        ]);
        assert_eq!(
            words,
            vec![
                "비밀".to_string(),
                "Secret".to_string(),
                "프로젝트X".to_string()
            ]
        );
        let long = "가".repeat(90);
        let normalized = normalize_sensitive_words(&[long]);
        assert_eq!(normalized[0].chars().count(), MAX_SENSITIVE_WORD_CHARS);
        let many: Vec<String> = (0..80).map(|i| format!("word{i}")).collect();
        assert_eq!(normalize_sensitive_words(&many).len(), MAX_SENSITIVE_WORDS);
        assert_eq!(
            parse_sensitive_words_text("alpha\r\nbeta,alpha"),
            vec!["alpha".to_string(), "beta".to_string()]
        );

        let mut c = Config::default();
        assert!(!c.clipboard.mask_sensitive);
        c.clipboard.mask_sensitive = true;
        c.clipboard.sensitive_words = vec!["  secret ".to_string(), "SECRET".to_string()];
        c.normalize();
        assert_eq!(c.clipboard.sensitive_words, vec!["secret".to_string()]);
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), c);
    }

    #[test]
    fn image_options_roundtrip_and_normalize() {
        let mut c = Config::default();
        c.clipboard.image_max_mb = 5;
        c.clipboard.image_max_items = 150;
        c.normalize();
        assert_eq!(c.clipboard.image_max_mb, 4);
        assert_eq!(c.clipboard.image_max_items, 100);
        c.clipboard.image_max_mb = 8;
        c.clipboard.image_max_items = 200;
        let text = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), c);
        let partial: Config = serde_json::from_str(r#"{"clipboard":{"enabled":true}}"#).unwrap();
        assert_eq!(partial.clipboard.image_max_mb, 4);
        assert_eq!(partial.clipboard.image_max_items, 100);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("dalbear-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut c = Config::default();
        c.auto_clean.interval_enabled = true;
        c.auto_clean.interval_minutes = 60;
        save_to(&path, &c).unwrap();
        assert_eq!(load_from(&path), c);
        assert_eq!(load_from(&dir.join("missing.json")), Config::default());
        std::fs::write(&path, "{ broken").unwrap();
        assert_eq!(load_from(&path), Config::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
