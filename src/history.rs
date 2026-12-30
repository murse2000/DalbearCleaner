//! Clean history records, persistence and display formatting.

use crate::cleaner::{CleanKind, CleanReport};
use crate::util::format_freed;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const MAX_RECORDS: usize = 50;
/// Defense-in-depth cap for files written/modified outside the app.
pub const MAX_HISTORY_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Full,
    CachePurge,
}

impl From<CleanKind> for RecordKind {
    fn from(kind: CleanKind) -> Self {
        match kind {
            CleanKind::Full => Self::Full,
            CleanKind::CachePurge => Self::CachePurge,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CleanRecord {
    pub time: String,
    pub manual: bool,
    pub kind: RecordKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta_30s: Option<i64>,
    pub freed_bytes: u64,
    pub duration_ms: u64,
    pub succeeded: Vec<String>,
    pub failed: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanHistory {
    pub records: Vec<CleanRecord>,
}

impl CleanHistory {
    pub fn push(&mut self, record: CleanRecord) {
        self.records.insert(0, record);
        self.records.truncate(MAX_RECORDS);
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    pub fn totals(&self) -> (usize, u64) {
        let total = self
            .records
            .iter()
            .fold(0u64, |acc, r| acc.saturating_add(r.freed_bytes));
        (self.records.len(), total)
    }
}

pub fn record_from_report(report: &CleanReport, manual: bool, time: String) -> CleanRecord {
    CleanRecord {
        time,
        manual,
        kind: RecordKind::from(report.kind),
        delta_30s: None,
        freed_bytes: report.freed_bytes,
        duration_ms: report.duration_ms,
        succeeded: report.succeeded.iter().map(|s| (*s).to_string()).collect(),
        failed: report.failed.iter().map(|s| (*s).to_string()).collect(),
    }
}

pub fn row_cells(record: &CleanRecord) -> [String; 4] {
    let kind = match (record.manual, record.kind) {
        (true, RecordKind::CachePurge) => "수동 캐시",
        (true, RecordKind::Full) => "수동",
        (false, RecordKind::CachePurge) => "자동 캐시",
        (false, RecordKind::Full) => "자동",
    };
    let details = if record.failed.is_empty() {
        format!("성공 {}개", record.succeeded.len())
    } else {
        format!("실패: {}", record.failed.join(", "))
    };
    let details = match record.delta_30s {
        Some(delta) => format!(
            "30초 {}{} · {details}",
            if delta < 0 { "-" } else { "+" },
            format_freed(delta.unsigned_abs())
        ),
        None => details,
    };
    [
        record.time.clone(),
        kind.to_string(),
        format_freed(record.freed_bytes),
        details,
    ]
}

pub(crate) fn ordinal(s: &str) -> Option<i64> {
    let year = s.get(0..4)?.parse::<i32>().ok()?;
    let day = crate::night_color::day_of_year(
        year,
        s.get(5..7)?.parse().ok()?,
        s.get(8..10)?.parse().ok()?,
    )?;
    let y = i64::from(year) - 1;
    Some(365 * y + y / 4 - y / 100 + y / 400 + i64::from(day))
}

pub fn statistics(h: &CleanHistory, today: &str) -> String {
    let Some(now) = ordinal(today) else {
        return String::new();
    };
    let mut days = [(0usize, 0u64); 7];
    let (mut manual, mut failures, mut measured, mut increased) = (0, 0, 0, 0);
    for r in &h.records {
        let Some(i) = ordinal(&r.time)
            .map(|t| now - t)
            .filter(|i| (0..7).contains(i))
        else {
            continue;
        };
        let (count, bytes) = &mut days[i as usize];
        *count += 1;
        *bytes = bytes.saturating_add(r.freed_bytes);
        manual += usize::from(r.manual);
        failures += usize::from(!r.failed.is_empty());
        if let Some(delta) = r.delta_30s {
            measured += 1;
            increased += usize::from(delta > 0);
        }
    }
    let total: usize = days.iter().map(|(n, _)| n).sum();
    let bytes = days.iter().fold(0u64, |sum, (_, b)| sum.saturating_add(*b));
    let mut text = format!(
        "최근 7일   {total}회   ·   직후 확보량 합계 {}\r\n수동 {manual}회   자동 {}회   일부 실패 {failures}회\r\n\r\n",
        format_freed(bytes),
        total - manual
    );
    for ((count, bytes), name) in days.iter().zip([
        "오늘", "어제", "2일 전", "3일 전", "4일 전", "5일 전", "6일 전",
    ]) {
        text.push_str(&format!(
            "{name}    {count}회    {}   {}\r\n",
            format_freed(*bytes),
            "▰".repeat((*count).min(10))
        ));
    }
    text.push_str(&format!("\r\n30초 뒤 가용량 증가   {increased} / {measured}건\r\n다른 앱의 메모리 사용 변화도 포함됩니다."));
    text
}
pub fn summary_text(history: &CleanHistory) -> String {
    if history.records.is_empty() {
        return "정리 기록이 아직 없습니다".to_string();
    }
    let (count, total) = history.totals();
    format!("총 {count}회 정리 · 누적 {} 확보", format_freed(total))
}

pub fn history_path() -> PathBuf {
    crate::config::data_dir().join("history.json")
}

pub fn load() -> CleanHistory {
    let path = history_path();
    match read_history(&path) {
        Ok(history) => history,
        Err(err) => {
            if path.exists() {
                crate::log::warn(&format!("정리 기록을 불러오지 못했습니다: {err}"));
            }
            CleanHistory::default()
        }
    }
}

fn read_history(path: &Path) -> Result<CleanHistory, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("정리 기록 읽기 실패: {e}"))?;
    let mut limited = file.take(MAX_HISTORY_FILE_BYTES + 1);
    let mut bytes = Vec::new();
    limited
        .read_to_end(&mut bytes)
        .map_err(|e| format!("정리 기록 읽기 실패: {e}"))?;
    if bytes.len() as u64 > MAX_HISTORY_FILE_BYTES {
        return Err(format!(
            "정리 기록 파일이 너무 큽니다 ({} bytes)",
            bytes.len()
        ));
    }
    let text =
        String::from_utf8(bytes).map_err(|_| "정리 기록 파일이 UTF-8이 아닙니다".to_string())?;
    let mut history: CleanHistory =
        serde_json::from_str(&text).map_err(|e| format!("정리 기록 파싱 실패: {e}"))?;
    history.records.truncate(MAX_RECORDS);
    Ok(history)
}

pub fn load_from(path: &Path) -> CleanHistory {
    read_history(path).unwrap_or_default()
}

pub fn save(history: &CleanHistory) -> Result<(), String> {
    save_to(&history_path(), history)
}

pub fn save_to(path: &Path, history: &CleanHistory) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("정리 기록 폴더 생성 실패: {e}"))?;
    }
    let json =
        serde_json::to_string_pretty(history).map_err(|e| format!("정리 기록 직렬화 실패: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("정리 기록 파일 쓰기 실패: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("정리 기록 파일 교체 실패: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::MIB;

    fn record(time: &str, manual: bool, kind: RecordKind, freed_bytes: u64) -> CleanRecord {
        CleanRecord {
            time: time.to_string(),
            manual,
            kind,
            delta_30s: None,
            freed_bytes,
            duration_ms: 12,
            succeeded: vec!["워킹 셋".to_string()],
            failed: Vec::new(),
        }
    }

    #[test]
    fn stats_roll_over_new_year_and_ignore_invalid_dates() {
        let mut h = CleanHistory::default();
        for t in ["2026-12-26", "2026-12-25", "2027-01-01", "bad"] {
            h.push(record(t, true, RecordKind::Full, MIB));
        }
        assert!(statistics(&h, "2027-01-01").contains("최근 7일   2회"));
    }

    #[test]
    fn old_records_and_signed_follow_up_round_trip() {
        let mut r = record("t", true, RecordKind::Full, MIB);
        let old = serde_json::to_string(&r).unwrap();
        assert!(!old.contains("delta_30s"));
        assert_eq!(serde_json::from_str::<CleanRecord>(&old).unwrap(), r);
        r.delta_30s = Some(-(MIB as i64));
        assert!(row_cells(&r)[3].contains("30초 -1 MB"));
        assert_eq!(
            serde_json::from_str::<CleanRecord>(&serde_json::to_string(&r).unwrap()).unwrap(),
            r
        );
    }

    #[test]
    fn record_from_report_maps_fields() {
        let report = CleanReport {
            kind: CleanKind::Full,
            available_before: 0,
            freed_bytes: 128 * MIB,
            duration_ms: 42,
            succeeded: vec!["워킹 셋"],
            failed: vec!["파일 캐시"],
        };
        let rec = record_from_report(&report, true, "2026-12-17 14:03".into());
        assert_eq!(rec.time, "2026-12-17 14:03");
        assert!(rec.manual);
        assert_eq!(rec.kind, RecordKind::Full);
        assert_eq!(rec.freed_bytes, 128 * MIB);
        assert_eq!(rec.duration_ms, 42);
        assert_eq!(rec.succeeded, vec!["워킹 셋".to_string()]);
        assert_eq!(rec.failed, vec!["파일 캐시".to_string()]);

        let cache = CleanReport {
            kind: CleanKind::CachePurge,
            available_before: 0,
            freed_bytes: 1,
            duration_ms: 2,
            succeeded: vec![],
            failed: vec![],
        };
        assert_eq!(
            record_from_report(&cache, false, "t".into()).kind,
            RecordKind::CachePurge
        );
    }

    #[test]
    fn row_cells_formats_kind_freed_and_failures() {
        let mut manual = record("2026-12-17 14:03", true, RecordKind::Full, 128 * MIB);
        manual.failed = vec!["파일 캐시".to_string()];
        assert_eq!(
            row_cells(&manual),
            [
                "2026-12-17 14:03".to_string(),
                "수동".to_string(),
                "128 MB".to_string(),
                "실패: 파일 캐시".to_string()
            ]
        );

        let cache = record(
            "2026-12-17 14:04",
            false,
            RecordKind::CachePurge,
            512 * 1024,
        );
        assert_eq!(
            row_cells(&cache),
            [
                "2026-12-17 14:04".to_string(),
                "자동 캐시".to_string(),
                "512 KB".to_string(),
                "성공 1개".to_string()
            ]
        );

        let manual_cache = record("2026-12-17 14:06", true, RecordKind::CachePurge, 256 * 1024);
        assert_eq!(
            row_cells(&manual_cache),
            [
                "2026-12-17 14:06".to_string(),
                "수동 캐시".to_string(),
                "256 KB".to_string(),
                "성공 1개".to_string()
            ]
        );

        let mut auto_full = record("2026-12-17 14:05", false, RecordKind::Full, 0);
        auto_full.succeeded = vec!["워킹 셋".into(), "파일 캐시".into()];
        assert_eq!(
            row_cells(&auto_full),
            [
                "2026-12-17 14:05".to_string(),
                "자동".to_string(),
                "0 MB".to_string(),
                "성공 2개".to_string()
            ]
        );
    }

    #[test]
    fn push_prepends_and_truncates_to_max() {
        let mut history = CleanHistory::default();
        for i in 0..(MAX_RECORDS + 5) {
            history.push(record(&format!("t{i}"), false, RecordKind::Full, i as u64));
        }
        assert_eq!(history.records.len(), MAX_RECORDS);
        assert_eq!(history.records[0].time, format!("t{}", MAX_RECORDS + 4));
        assert_eq!(history.records[MAX_RECORDS - 1].time, "t5".to_string());
    }

    #[test]
    fn totals_and_summary() {
        let mut history = CleanHistory::default();
        assert_eq!(summary_text(&history), "정리 기록이 아직 없습니다");
        assert_eq!(history.totals(), (0, 0));

        history.push(record("a", true, RecordKind::Full, 128 * MIB));
        history.push(record("b", false, RecordKind::Full, 512 * MIB));
        assert_eq!(history.totals(), (2, 640 * MIB));
        assert_eq!(summary_text(&history), "총 2회 정리 · 누적 640 MB 확보");
    }

    #[test]
    fn clear_removes_records() {
        let mut history = CleanHistory::default();
        history.push(record("a", true, RecordKind::Full, 10));
        history.clear();
        assert!(history.records.is_empty());
        assert_eq!(history.totals(), (0, 0));
        assert_eq!(summary_text(&history), "정리 기록이 아직 없습니다");
    }

    #[test]
    fn totals_saturates_on_overflow() {
        let mut history = CleanHistory::default();
        history.push(record("a", true, RecordKind::Full, u64::MAX));
        history.push(record("b", false, RecordKind::Full, 10));
        assert_eq!(history.totals(), (2, u64::MAX));
    }

    #[test]
    fn load_from_rejects_oversized_file_and_truncates_extra_records() {
        let dir =
            std::env::temp_dir().join(format!("dalbear-history-limits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.json");

        let mut history = CleanHistory::default();
        history.push(record("kept", true, RecordKind::Full, 1));
        let mut oversized = serde_json::to_string(&history).unwrap();
        oversized.push_str(&" ".repeat(MAX_HISTORY_FILE_BYTES as usize + 1));
        std::fs::write(&path, oversized).unwrap();
        assert_eq!(load_from(&path), CleanHistory::default());

        let mut many = CleanHistory {
            records: vec![record("x", false, RecordKind::Full, 5); MAX_RECORDS + 3],
        };
        std::fs::write(&path, serde_json::to_string(&many).unwrap()).unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.records.len(), MAX_RECORDS);
        many.records.truncate(MAX_RECORDS);
        assert_eq!(loaded, many);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_load_roundtrip_handles_missing_and_corrupt() {
        let dir = std::env::temp_dir().join(format!("dalbear-history-{}", std::process::id()));
        let path = dir.join("history.json");

        let mut history = CleanHistory::default();
        history.push(record(
            "2026-12-17 10:00",
            true,
            RecordKind::Full,
            128 * MIB,
        ));
        save_to(&path, &history).unwrap();
        assert_eq!(load_from(&path), history);

        assert_eq!(
            load_from(&dir.join("missing.json")),
            CleanHistory::default()
        );
        std::fs::write(&path, "{ broken").unwrap();
        assert_eq!(load_from(&path), CleanHistory::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
