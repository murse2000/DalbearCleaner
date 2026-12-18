//! Persistent settings (`%LOCALAPPDATA%\DalbearCleaner\config.json`).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const PERCENT_OPTIONS: [u32; 13] = [30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90];
pub const INTERVAL_OPTIONS: [u32; 7] = [5, 10, 20, 30, 40, 50, 60];
pub const CACHE_MIN_OPTIONS: [u32; 4] = [512, 1024, 2048, 4096];
pub const FREE_MAX_OPTIONS: [u32; 5] = [1024, 2048, 4096, 8192, 16384];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub auto_clean: AutoCleanConfig,
    pub targets: TargetConfig,
    pub general: GeneralConfig,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub run_at_startup: bool,
    pub clean_on_tray_click: bool,
    pub auto_check_updates: bool,
    pub hotkey_enabled: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            run_at_startup: false,
            clean_on_tray_click: true,
            auto_check_updates: true,
            hotkey_enabled: false,
        }
    }
}

impl Config {
    /// Clamp numeric fields to the values offered by the UI.
    pub fn normalize(&mut self) {
        let a = &mut self.auto_clean;
        a.physical_percent = snap(a.physical_percent, &PERCENT_OPTIONS, 90);
        a.pagefile_percent = snap(a.pagefile_percent, &PERCENT_OPTIONS, 90);
        a.working_set_percent = snap(a.working_set_percent, &PERCENT_OPTIONS, 90);
        a.interval_minutes = snap(a.interval_minutes, &INTERVAL_OPTIONS, 30);
        a.cache_min_mb = snap(a.cache_min_mb, &CACHE_MIN_OPTIONS, 1024);
        a.free_max_mb = snap(a.free_max_mb, &FREE_MAX_OPTIONS, 4096);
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
        assert!(c.general.clean_on_tray_click);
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
    fn json_roundtrip_and_partial_file() {
        let mut c = Config::default();
        c.auto_clean.physical_percent_enabled = true;
        c.targets.standby_list = true;
        c.general.clean_on_tray_click = false;
        let text = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(c, back);

        // Missing fields fall back to defaults, unknown fields are ignored.
        let partial: Config =
            serde_json::from_str(r#"{"general":{"clean_on_tray_click":false},"mystery":1}"#)
                .unwrap();
        assert!(!partial.general.clean_on_tray_click);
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
