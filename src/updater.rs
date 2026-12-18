//! GitHub Releases based self-update: check → confirm → download → verify → replace → restart.

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const REPO_OWNER: &str = "murse2000";
pub const REPO_NAME: &str = "DalbearCleaner";
pub const RELEASE_API_URL: &str =
    "https://api.github.com/repos/murse2000/DalbearCleaner/releases/latest";
pub const ASSET_EXE: &str = "DalbearCleaner.exe";
pub const ASSET_SHA256: &str = "DalbearCleaner.exe.sha256";
pub const MAX_RELEASE_JSON_BYTES: usize = 1024 * 1024;
pub const MAX_CHECKSUM_BYTES: usize = 8 * 1024;
pub const MAX_EXE_BYTES: usize = 64 * 1024 * 1024;
pub const UPDATE_RECHECK_SECS: u64 = 24 * 60 * 60;
pub const MAX_RELEASE_NOTE_LINES: usize = 12;
pub const MAX_RELEASE_NOTE_CHARS: usize = 600;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: Version,
    pub tag: String,
    pub exe_url: String,
    pub sha256_url: String,
    pub exe_size: u64,
    pub notes: String,
    pub html_url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate { version: Version },
    Available(AvailableUpdate),
    Downloading { version: Version },
    Installing { version: Version },
    Failed { message: String },
}

impl UpdateState {
    pub fn menu_install_label(&self) -> Option<String> {
        match self {
            UpdateState::Available(update) => Some(format!("v{} 업데이트 설치", update.version)),
            _ => None,
        }
    }

    pub fn status_text(&self) -> String {
        match self {
            UpdateState::Idle => "업데이트를 확인하지 않았습니다".to_string(),
            UpdateState::Checking => "업데이트 확인 중...".to_string(),
            UpdateState::UpToDate { version } => format!("최신 버전입니다 (v{version})"),
            UpdateState::Available(update) => {
                format!("새 버전 v{}을(를) 사용할 수 있습니다", update.version)
            }
            UpdateState::Downloading { version } => format!("v{version} 다운로드 중..."),
            UpdateState::Installing { version } => format!("v{version} 적용 중..."),
            UpdateState::Failed { message } => format!("업데이트 실패: {message}"),
        }
    }

    /// Caption and enabled state for the update button in settings.
    pub fn primary_button(&self) -> (String, bool) {
        match self {
            UpdateState::Idle => ("업데이트 확인".to_string(), true),
            UpdateState::Checking => ("확인 중...".to_string(), false),
            UpdateState::UpToDate { .. } => ("업데이트 확인".to_string(), true),
            UpdateState::Available(update) => (format!("v{} 설치", update.version), true),
            UpdateState::Downloading { .. } => ("다운로드 중...".to_string(), false),
            UpdateState::Installing { .. } => ("적용 중...".to_string(), false),
            UpdateState::Failed { .. } => ("다시 확인".to_string(), true),
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            UpdateState::Checking
                | UpdateState::Downloading { .. }
                | UpdateState::Installing { .. }
        )
    }
}

pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or_else(|_| Version::new(0, 1, 0))
}

/// Parse release tags such as "v0.1.1" or "0.2.0".
pub fn parse_tag_version(tag: &str) -> Option<Version> {
    let trimmed = tag.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(stripped).ok()
}

pub fn is_newer(current: &Version, remote_tag: &str) -> bool {
    parse_tag_version(remote_tag).is_some_and(|remote| remote > *current)
}

pub fn parse_release(json: &str) -> Result<ReleaseInfo, String> {
    serde_json::from_str(json).map_err(|e| format!("릴리스 정보를 해석할 수 없습니다: {e}"))
}

/// Normalize and shorten release notes for the install confirmation dialog.
pub fn summarize_release_notes(notes: &str) -> String {
    let normalized = notes.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return "릴리스 노트가 없습니다.".to_string();
    }
    let lines: Vec<&str> = trimmed.lines().collect();
    let mut truncated = lines.len() > MAX_RELEASE_NOTE_LINES;
    let mut out = lines
        .iter()
        .take(MAX_RELEASE_NOTE_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if out.chars().count() > MAX_RELEASE_NOTE_CHARS {
        out = out.chars().take(MAX_RELEASE_NOTE_CHARS).collect();
        truncated = true;
    }
    if truncated {
        out.push('…');
    }
    out
}

pub fn update_prompt_text(update: &AvailableUpdate) -> String {
    format!(
        "DalbearCleaner v{} 버전으로 업데이트하시겠습니까?\n\n{}\n\n다운로드하고 확인한 뒤 프로그램을 다시 시작합니다.",
        update.version,
        summarize_release_notes(&update.notes)
    )
}

/// Pick the installable asset when the release is newer than `current`.
pub fn select_update(
    release: &ReleaseInfo,
    current: &Version,
) -> Result<Option<AvailableUpdate>, String> {
    let Some(version) = parse_tag_version(&release.tag_name) else {
        return Err(format!(
            "릴리스 태그를 해석할 수 없습니다: {}",
            release.tag_name
        ));
    };
    if version <= *current {
        return Ok(None);
    }
    let exe = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_EXE))
        .ok_or_else(|| format!("릴리스에 {ASSET_EXE} 자산이 없습니다"))?;
    let checksum = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(ASSET_SHA256))
        .ok_or_else(|| format!("릴리스에 {ASSET_SHA256} 자산이 없습니다"))?;
    Ok(Some(AvailableUpdate {
        version,
        tag: release.tag_name.clone(),
        exe_url: exe.browser_download_url.clone(),
        sha256_url: checksum.browser_download_url.clone(),
        exe_size: exe.size,
        notes: release.body.clone(),
        html_url: release.html_url.clone(),
    }))
}

/// Parse `sha256sum`-style checksum text into a lowercase 64-char hex digest.
pub fn parse_checksum(text: &str) -> Option<String> {
    let first = text.split_whitespace().next()?;
    if first.len() == 64 && first.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(first.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn api_headers() -> String {
    format!(
        "User-Agent: DalbearCleaner/{}\r\nAccept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn download_headers() -> String {
    format!(
        "User-Agent: DalbearCleaner/{}\r\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Query the latest GitHub release. `Ok(None)` means we are up to date.
pub fn check_for_update(current: &Version) -> Result<Option<AvailableUpdate>, String> {
    let body = crate::winhttp::http_get(RELEASE_API_URL, &api_headers(), MAX_RELEASE_JSON_BYTES)
        .map_err(|e| {
            if e.contains("404") {
                "게시된 릴리스가 없습니다".to_string()
            } else {
                e
            }
        })?;
    let text = String::from_utf8(body).map_err(|_| "릴리스 응답이 UTF-8이 아닙니다".to_string())?;
    let release = parse_release(&text)?;
    select_update(&release, current)
}

pub fn update_dir() -> PathBuf {
    crate::config::data_dir().join("update")
}

/// Download the exe and checksum, verify size + SHA-256, and save the new exe into `dir`.
pub fn download_and_verify(update: &AvailableUpdate, dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("업데이트 폴더 생성 실패: {e}"))?;

    let checksum_bytes =
        crate::winhttp::http_get(&update.sha256_url, &download_headers(), MAX_CHECKSUM_BYTES)?;
    let checksum_text = String::from_utf8_lossy(&checksum_bytes);
    let expected = parse_checksum(&checksum_text)
        .ok_or_else(|| "체크섬 파일 형식이 올바르지 않습니다".to_string())?;

    let bytes = crate::winhttp::http_get(&update.exe_url, &download_headers(), MAX_EXE_BYTES)?;

    if update.exe_size > 0 && bytes.len() as u64 != update.exe_size {
        return Err(format!(
            "다운로드 크기가 릴리스 정보와 다릅니다 ({} != {})",
            bytes.len(),
            update.exe_size
        ));
    }
    if bytes.len() < 2 || &bytes[..2] != b"MZ" {
        return Err("다운로드한 파일이 실행 파일이 아닙니다".to_string());
    }
    let actual = sha256_hex(&bytes);
    if actual != expected {
        return Err("다운로드한 파일의 SHA-256이 일치하지 않습니다".to_string());
    }

    let target = dir.join(format!("DalbearCleaner-{}.exe.new", update.version));
    std::fs::write(&target, &bytes).map_err(|e| format!("새 버전 파일 저장 실패: {e}"))?;
    Ok(target)
}

/// Copy the verified download next to the install target so the later rename
/// stays on the same volume.
pub fn stage_next_to_install(prepared: &Path, install_path: &Path) -> Result<PathBuf, String> {
    let staged = install_path.with_extension("exe.new");
    if staged == prepared {
        return Ok(staged);
    }
    std::fs::copy(prepared, &staged).map_err(|e| format!("새 버전 파일 준비 실패: {e}"))?;
    Ok(staged)
}

/// Rename the running exe to `.old`, move the verified exe into place and start it.
/// Restores the backup if anything fails. The caller should exit on success.
pub fn apply_update(
    prepared: &Path,
    install_path: &Path,
    current_version: &str,
) -> Result<(), String> {
    let staged = stage_next_to_install(prepared, install_path)?;
    let backup = backup_path(install_path);
    let _ = std::fs::remove_file(&backup);

    if let Err(e) = std::fs::rename(install_path, &backup) {
        let _ = std::fs::remove_file(&staged);
        return Err(format!("기존 실행 파일 이름 변경 실패: {e}"));
    }

    if let Err(e) = std::fs::rename(&staged, install_path) {
        let _ = std::fs::rename(&backup, install_path);
        let _ = std::fs::remove_file(&staged);
        return Err(format!("새 버전 파일 교체 실패: {e}"));
    }

    if let Err(e) = spawn_new_version(install_path, current_version) {
        let _ = std::fs::remove_file(install_path);
        let _ = std::fs::rename(&backup, install_path);
        return Err(e);
    }
    let _ = std::fs::remove_file(prepared);
    Ok(())
}

fn spawn_new_version(exe_path: &Path, current_version: &str) -> Result<(), String> {
    std::process::Command::new(exe_path)
        .arg("--updated")
        .arg(current_version)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("새 버전 실행 실패: {e}"))
}

pub fn backup_path(install_path: &Path) -> PathBuf {
    install_path.with_extension("exe.old")
}

/// Remove a leftover `.old` executable from a previous update (best effort).
pub fn cleanup_old_executable() {
    if let Ok(exe) = std::env::current_exe() {
        let backup = backup_path(&exe);
        let _ = std::fs::remove_file(backup);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
        "tag_name": "v0.2.0",
        "name": "DalbearCleaner v0.2.0",
        "body": "Bug fixes",
        "html_url": "https://github.com/murse2000/DalbearCleaner/releases/tag/v0.2.0",
        "assets": [
            {"name": "DalbearCleaner.exe", "browser_download_url": "https://example.com/DalbearCleaner.exe", "size": 1234},
            {"name": "DalbearCleaner.exe.sha256", "browser_download_url": "https://example.com/DalbearCleaner.exe.sha256", "size": 80}
        ]
    }"#;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn parses_tags_and_compares_versions() {
        assert_eq!(parse_tag_version("v0.2.0"), Some(v("0.2.0")));
        assert_eq!(parse_tag_version("V1.0.0"), Some(v("1.0.0")));
        assert_eq!(parse_tag_version("0.1.1"), Some(v("0.1.1")));
        assert_eq!(
            parse_tag_version("  v0.1.1-beta.1 "),
            Some(Version::parse("0.1.1-beta.1").unwrap())
        );
        assert_eq!(parse_tag_version("latest"), None);
        assert_eq!(parse_tag_version("v"), None);

        assert!(is_newer(&v("0.1.0"), "v0.1.1"));
        assert!(is_newer(&v("0.1.0"), "v0.2.0"));
        assert!(!is_newer(&v("0.1.0"), "v0.1.0"));
        assert!(!is_newer(&v("0.2.0"), "v0.1.9"));
        assert!(!is_newer(&v("0.1.0"), "nightly"));
    }

    #[test]
    fn parses_release_json_leniently() {
        let release = parse_release(SAMPLE_JSON).unwrap();
        assert_eq!(release.tag_name, "v0.2.0");
        assert_eq!(release.body, "Bug fixes");
        assert_eq!(release.assets.len(), 2);
        let minimal: ReleaseInfo = parse_release(r#"{"tag_name":"v1.0.0","assets":[]}"#).unwrap();
        assert_eq!(minimal.name, "");
        assert_eq!(minimal.body, "");
        assert!(parse_release("not json").is_err());
    }

    #[test]
    fn selects_update_only_when_newer_and_assets_exist() {
        let release = parse_release(SAMPLE_JSON).unwrap();
        let update = select_update(&release, &v("0.1.0"))
            .unwrap()
            .expect("update expected");
        assert_eq!(update.version, v("0.2.0"));
        assert_eq!(update.exe_url, "https://example.com/DalbearCleaner.exe");
        assert_eq!(
            update.sha256_url,
            "https://example.com/DalbearCleaner.exe.sha256"
        );
        assert_eq!(update.exe_size, 1234);

        assert_eq!(select_update(&release, &v("0.2.0")).unwrap(), None);
        assert_eq!(select_update(&release, &v("0.3.0")).unwrap(), None);

        let bad_tag = ReleaseInfo {
            tag_name: "beta".into(),
            ..release.clone()
        };
        assert!(select_update(&bad_tag, &v("0.1.0")).is_err());

        let no_exe = ReleaseInfo {
            assets: vec![release.assets[1].clone()],
            ..release.clone()
        };
        assert!(select_update(&no_exe, &v("0.1.0")).is_err());

        let no_sha = ReleaseInfo {
            assets: vec![release.assets[0].clone()],
            ..release.clone()
        };
        assert!(select_update(&no_sha, &v("0.1.0")).is_err());
    }

    #[test]
    fn parses_checksums_and_hashes() {
        let digest = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        assert_eq!(
            parse_checksum(&format!("{digest}  DalbearCleaner.exe\n")),
            Some(digest.to_ascii_lowercase())
        );
        assert_eq!(parse_checksum(digest), Some(digest.to_ascii_lowercase()));
        assert_eq!(parse_checksum("zzzz"), None);
        assert_eq!(parse_checksum(&"a".repeat(63)), None);
        assert_eq!(parse_checksum(""), None);
        assert_eq!(sha256_hex(b"abc"), digest.to_ascii_lowercase());
    }

    #[test]
    fn update_state_texts() {
        let release = parse_release(SAMPLE_JSON).unwrap();
        let update = select_update(&release, &v("0.1.0")).unwrap().unwrap();

        assert_eq!(
            UpdateState::Idle.status_text(),
            "업데이트를 확인하지 않았습니다"
        );
        assert_eq!(
            UpdateState::Checking.primary_button(),
            ("확인 중...".to_string(), false)
        );
        assert_eq!(
            UpdateState::UpToDate {
                version: v("0.1.0")
            }
            .status_text(),
            "최신 버전입니다 (v0.1.0)"
        );
        let available = UpdateState::Available(update.clone());
        assert_eq!(
            available.menu_install_label(),
            Some("v0.2.0 업데이트 설치".to_string())
        );
        assert_eq!(
            available.primary_button(),
            ("v0.2.0 설치".to_string(), true)
        );
        assert_eq!(
            available.status_text(),
            "새 버전 v0.2.0을(를) 사용할 수 있습니다"
        );
        assert_eq!(
            UpdateState::Downloading {
                version: v("0.2.0")
            }
            .status_text(),
            "v0.2.0 다운로드 중..."
        );
        assert!(
            UpdateState::Installing {
                version: v("0.2.0")
            }
            .is_busy()
        );
        assert!(!available.is_busy());
        assert_eq!(
            UpdateState::Failed {
                message: "HTTP 500".into()
            }
            .status_text(),
            "업데이트 실패: HTTP 500"
        );
        assert_eq!(UpdateState::Checking.menu_install_label(), None);
    }

    #[test]
    fn summarize_release_notes_normalizes_and_handles_empty() {
        assert_eq!(
            summarize_release_notes("  \r\n \n"),
            "릴리스 노트가 없습니다."
        );
        let text = summarize_release_notes("첫 줄\r\n\r\n둘째 줄\r\n");
        assert_eq!(text, "첫 줄\n\n둘째 줄");
    }

    #[test]
    fn summarize_release_notes_caps_lines_and_chars_with_ellipsis() {
        let many: String = (0..30).map(|i| format!("line {i}\n")).collect();
        let capped = summarize_release_notes(&many);
        assert!(capped.lines().count() <= 12, "{capped}");
        assert!(capped.ends_with('…'));
        let long = "가".repeat(1000);
        let cut = summarize_release_notes(&long);
        assert!(cut.ends_with('…'));
        assert!(cut.chars().count() <= 601);
    }

    #[test]
    fn update_prompt_includes_version_notes_and_restart_hint() {
        let release = parse_release(SAMPLE_JSON).unwrap();
        let mut update = select_update(&release, &v("0.1.0")).unwrap().unwrap();
        update.notes = "버그 수정\n성능 개선".into();
        let prompt = update_prompt_text(&update);
        assert!(prompt.contains("v0.2.0"));
        assert!(prompt.contains("버그 수정\n성능 개선"));
        assert!(prompt.contains("다시 시작"));
    }

    #[test]
    fn backup_path_appends_old() {
        assert_eq!(
            backup_path(Path::new(r"D:\App\DalbearCleaner.exe")),
            PathBuf::from(r"D:\App\DalbearCleaner.exe.old")
        );
    }

    #[test]
    fn stage_next_to_install_copies_beside_install_target() {
        let base = std::env::temp_dir().join(format!("dalbear-stage-{}", std::process::id()));
        let src_dir = base.join("update");
        let dst_dir = base.join("install");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();
        let prepared = src_dir.join("DalbearCleaner-0.2.0.exe.new");
        std::fs::write(&prepared, b"MZ-new-binary").unwrap();
        let install = dst_dir.join("DalbearCleaner.exe");
        std::fs::write(&install, b"MZ-old-binary").unwrap();

        let staged = stage_next_to_install(&prepared, &install).unwrap();
        assert_eq!(staged.parent(), Some(dst_dir.as_path()));
        assert_eq!(std::fs::read(&staged).unwrap(), b"MZ-new-binary");
        assert_eq!(std::fs::read(&install).unwrap(), b"MZ-old-binary");

        let missing = dst_dir.join("missing").join("DalbearCleaner.exe");
        assert!(stage_next_to_install(&prepared, &missing).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
