//! Settings + clipboard history backup export/import (plain JSON or
//! DPAPI-encrypted for the current Windows account).

use crate::clipboard_history::{self, ClipboardHistory};
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::core::{PCWSTR, PWSTR};

pub const BACKUP_VERSION: u32 = 1;
pub const BACKUP_MAGIC: &[u8] = b"DBKB1";
pub const MAX_BACKUP_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackupFile {
    pub version: u32,
    #[serde(default)]
    pub app_version: String,
    pub config: Config,
    pub clipboard: ClipboardHistory,
}

impl BackupFile {
    fn new(config: &Config, clipboard: &ClipboardHistory) -> Self {
        Self {
            version: BACKUP_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            config: config.clone(),
            clipboard: clipboard.clone(),
        }
    }
}

pub fn plain_json(config: &Config, clipboard: &ClipboardHistory) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(&BackupFile::new(config, clipboard))
        .map_err(|e| format!("백업 직렬화 실패: {e}"))
}

pub fn encrypted_blob(config: &Config, clipboard: &ClipboardHistory) -> Result<Vec<u8>, String> {
    let plain = plain_json(config, clipboard)?;
    let cipher = clipboard_history::dpapi_protect(&plain)?;
    let mut out = Vec::with_capacity(BACKUP_MAGIC.len() + cipher.len());
    out.extend_from_slice(BACKUP_MAGIC);
    out.extend_from_slice(&cipher);
    Ok(out)
}

pub fn parse_backup(bytes: &[u8]) -> Result<BackupFile, String> {
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err("백업 파일이 너무 큽니다".to_string());
    }
    let json: Vec<u8> = if let Some(cipher) = bytes.strip_prefix(BACKUP_MAGIC) {
        clipboard_history::dpapi_unprotect(cipher)?
    } else {
        let text = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        text.to_vec()
    };
    let mut backup: BackupFile =
        serde_json::from_slice(&json).map_err(|e| format!("백업 파일 형식이 아닙니다: {e}"))?;
    if backup.version != BACKUP_VERSION {
        return Err(format!(
            "지원하지 않는 백업 버전입니다 ({})",
            backup.version
        ));
    }
    backup.config.normalize();
    Ok(backup)
}

pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("백업 폴더 생성 실패: {e}"))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("백업 파일 쓰기 실패: {e}"))
}

pub fn read_file(path: &Path) -> Result<BackupFile, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("백업 파일을 열지 못했습니다: {e}"))?;
    if meta.len() > MAX_BACKUP_BYTES {
        return Err("백업 파일이 너무 큽니다".to_string());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("백업 파일 읽기 실패: {e}"))?;
    parse_backup(&bytes)
}

fn pick_file(owner: HWND, save: bool, title: &str, default_name: Option<&str>) -> Option<PathBuf> {
    let mut buf = [0u16; 1024];
    if let Some(name) = default_name {
        for (i, unit) in name.encode_utf16().enumerate() {
            if i + 1 < buf.len() {
                buf[i] = unit;
            }
        }
    }
    let filter: Vec<u16> = "DalbearCleaner 백업 (*.dbk)\0*.dbk\0모든 파일 (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title_w = crate::util::wide(title);
    let def_ext = crate::util::wide("dbk");
    let flags = OFN_EXPLORER
        | OFN_PATHMUSTEXIST
        | OFN_HIDEREADONLY
        | OFN_NOCHANGEDIR
        | if save {
            OFN_OVERWRITEPROMPT
        } else {
            OFN_FILEMUSTEXIST
        };
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        Flags: flags,
        ..Default::default()
    };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if !ok.as_bool() {
        return None;
    }
    let len = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

pub fn choose_export_path(owner: HWND) -> Option<PathBuf> {
    let stamp: String = crate::util::local_datetime()
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let default_name = format!("DalbearBackup-{stamp}.dbk");
    pick_file(
        owner,
        true,
        "DalbearCleaner 설정·기록 내보내기",
        Some(&default_name),
    )
}

pub fn choose_import_path(owner: HWND) -> Option<PathBuf> {
    pick_file(owner, false, "DalbearCleaner 설정·기록 가져오기", None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard_history::ClipboardImage;
    use crate::config::ThemeMode;

    fn sample() -> (Config, ClipboardHistory) {
        let mut cfg = Config::default();
        cfg.general.theme = ThemeMode::Dark;
        cfg.clipboard.enabled = true;
        cfg.clipboard.excluded_apps = vec!["bankapp.exe".to_string()];
        cfg.clipboard.sensitive_words = vec!["secret".to_string()];
        let mut history = ClipboardHistory::default();
        history.push_text("hello", "2026-12-20 10:00", 10);
        history.push_image(
            ClipboardImage {
                png_base64: "iVBORw0KGgo=".to_string(),
                width: 4,
                height: 3,
                bytes: 12,
            },
            "2026-12-20 10:01",
            11,
        );
        (cfg, history)
    }

    #[test]
    fn plain_backup_roundtrips_and_normalizes() {
        let (cfg, history) = sample();
        let bytes = plain_json(&cfg, &history).unwrap();
        let parsed = parse_backup(&bytes).unwrap();
        assert_eq!(parsed.version, BACKUP_VERSION);
        assert_eq!(parsed.config, cfg);
        assert_eq!(parsed.clipboard, history);
        // UTF-8 BOM is accepted.
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(&bytes);
        assert_eq!(parse_backup(&with_bom).unwrap(), parsed);
    }

    #[test]
    fn encrypted_backup_uses_dpapi_and_roundtrips() {
        let (cfg, history) = sample();
        let bytes = encrypted_blob(&cfg, &history).unwrap();
        assert!(bytes.starts_with(BACKUP_MAGIC));
        assert!(!bytes.windows(5).any(|w| w == b"hello"));
        let parsed = parse_backup(&bytes).unwrap();
        assert_eq!(parsed.config, cfg);
        assert_eq!(parsed.clipboard, history);
    }

    #[test]
    fn file_roundtrip_and_invalid_backups_fail() {
        let dir = std::env::temp_dir().join(format!("dalbear-backup-{}", std::process::id()));
        let path = dir.join("backup.dbk");
        let (cfg, history) = sample();
        let bytes = plain_json(&cfg, &history).unwrap();
        write_file(&path, &bytes).unwrap();
        assert_eq!(read_file(&path).unwrap().config, cfg);
        assert!(read_file(&dir.join("missing.dbk")).is_err());

        assert!(parse_backup(b"not json").is_err());
        let mut wrong_version: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        wrong_version["version"] = serde_json::json!(99);
        assert!(parse_backup(&serde_json::to_vec(&wrong_version).unwrap()).is_err());
        let mut bad_cipher = BACKUP_MAGIC.to_vec();
        bad_cipher.extend_from_slice(b"broken");
        assert!(parse_backup(&bad_cipher).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
