//! Pure UI formatting and layout helpers.

use crate::cleaner::{CleanKind, CleanReport};
use crate::config::TrayClickAction;
use crate::memory::Metrics;
use crate::util::{MIB, format_freed_phrase, format_mb, format_percent};

pub fn scale_logical(v: i32, dpi: u32) -> i32 {
    (v as f64 * dpi as f64 / 96.0).round() as i32
}

pub fn metric_value_texts(m: &Metrics) -> [String; 4] {
    [
        format!(
            "{} / {} ({} 사용 중)",
            format_mb(m.used_phys() / MIB),
            format_mb(m.total_phys / MIB),
            format_percent(m.phys_pct())
        ),
        format!(
            "{} / {} ({} 사용 중)",
            format_mb(m.commit_used / MIB),
            format_mb(m.commit_total / MIB),
            format_percent(m.commit_pct())
        ),
        format!(
            "{} ({} 사용 중)",
            format_mb(m.ws_total / MIB),
            format_percent(m.ws_pct())
        ),
        format!(
            "{} ({} 사용 중)",
            format_mb(m.cached_bytes / MIB),
            format_percent(m.cached_pct())
        ),
    ]
}

pub fn format_last_report(manual: bool, time: &str, report: &CleanReport) -> String {
    let prefix = if manual {
        "마지막 정리"
    } else {
        "마지막 자동 정리"
    };
    if !report.any_success() {
        return format!("{prefix}: {time} · 정리 실패");
    }
    let freed = format_freed_phrase(report.freed_bytes);
    if report.any_failed() {
        format!("{prefix}: {time} · {freed} (일부 항목 실패)")
    } else {
        format!("{prefix}: {time} · {freed}")
    }
}

/// Completion balloon text for a manual clean, including failed targets.
pub fn manual_clean_balloon_text(report: &CleanReport) -> String {
    let prefix = match report.kind {
        CleanKind::Full => "메모리 정리 완료",
        CleanKind::CachePurge => "스탠바이 캐시 비우기 완료",
    };
    let mut text = format!("{prefix} · {}", format_freed_phrase(report.freed_bytes));
    if report.any_failed() {
        text.push_str(&format!("\n일부 항목 실패: {}", report.failed.join(", ")));
    }
    text
}

pub fn tray_hint_text(action: TrayClickAction) -> &'static str {
    match action {
        TrayClickAction::Clean => "트레이 아이콘을 클릭하면 바로 메모리를 정리합니다.",
        TrayClickAction::OpenWindow => "트레이 아이콘을 클릭하면 이 창을 엽니다.",
        TrayClickAction::Nothing => "트레이 아이콘 클릭 동작이 꺼져 있습니다.",
    }
}

fn parse_coordinate(text: &str) -> Option<f64> {
    let normalized = text.trim().replace(',', ".");
    let value: f64 = normalized.parse().ok()?;
    value.is_finite().then_some(value)
}

pub fn parse_latitude(text: &str) -> Option<f64> {
    parse_coordinate(text).filter(|v| (-90.0..=90.0).contains(v))
}

pub fn parse_longitude(text: &str) -> Option<f64> {
    parse_coordinate(text).filter(|v| (-180.0..=180.0).contains(v))
}

/// ListView column widths (logical: 96/64/58/116 = 334) scaled for DPI.
pub fn history_column_widths(dpi: u32) -> [i32; 4] {
    [96, 64, 58, 116].map(|w| scale_logical(w, dpi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner::{CleanKind, CleanReport};

    fn sample() -> Metrics {
        Metrics {
            total_phys: 32 * 1024 * MIB,
            avail_phys: 28 * 1024 * MIB,
            commit_total: 40 * 1024 * MIB,
            commit_used: 8 * 1024 * MIB,
            ws_total: 4 * 1024 * MIB,
            cached_bytes: 8 * 1024 * MIB,
        }
    }

    #[test]
    fn history_column_widths_scale_with_dpi_and_fit_client() {
        let w96 = history_column_widths(96);
        assert_eq!(w96, [96, 64, 58, 116]);
        let w120 = history_column_widths(120);
        assert_eq!(w120, [120, 80, 73, 145]);
        assert!(w96.iter().sum::<i32>() <= 360 - 20);
        assert!(w120.iter().sum::<i32>() <= scale_logical(360, 120) - 25);
    }

    #[test]
    fn manual_clean_balloon_lists_failed_targets() {
        let ok = CleanReport {
            kind: CleanKind::Full,
            available_before: 0,
            freed_bytes: 128 * MIB,
            duration_ms: 1,
            succeeded: vec!["워킹 셋"],
            failed: vec![],
        };
        assert_eq!(
            manual_clean_balloon_text(&ok),
            "메모리 정리 완료 · 128 MB 확보"
        );
        let partial = CleanReport {
            failed: vec!["파일 캐시", "레지스트리 캐시"],
            ..ok
        };
        assert_eq!(
            manual_clean_balloon_text(&partial),
            "메모리 정리 완료 · 128 MB 확보\n일부 항목 실패: 파일 캐시, 레지스트리 캐시"
        );

        let cache_ok = CleanReport {
            kind: CleanKind::CachePurge,
            available_before: 0,
            freed_bytes: 512 * 1024,
            duration_ms: 1,
            succeeded: vec!["스탠바이 목록(캐시)"],
            failed: vec![],
        };
        assert_eq!(
            manual_clean_balloon_text(&cache_ok),
            "스탠바이 캐시 비우기 완료 · 512 KB 확보"
        );
        let cache_failed = CleanReport {
            failed: vec!["스탠바이 목록(캐시)"],
            ..cache_ok
        };
        assert_eq!(
            manual_clean_balloon_text(&cache_failed),
            "스탠바이 캐시 비우기 완료 · 512 KB 확보\n일부 항목 실패: 스탠바이 목록(캐시)"
        );
    }

    #[test]
    fn formats_four_metric_rows() {
        let rows = metric_value_texts(&sample());
        assert_eq!(rows[0], "4,096 MB / 32,768 MB (12.5% 사용 중)");
        assert_eq!(rows[1], "8,192 MB / 40,960 MB (20.0% 사용 중)");
        assert_eq!(rows[2], "4,096 MB (12.5% 사용 중)");
        assert_eq!(rows[3], "8,192 MB (25.0% 사용 중)");
    }

    #[test]
    fn formats_last_report_for_manual_and_automatic_results() {
        let report = CleanReport {
            kind: CleanKind::Full,
            available_before: 0,
            freed_bytes: 128 * MIB,
            duration_ms: 10,
            succeeded: vec!["워킹 셋"],
            failed: vec![],
        };
        assert_eq!(
            format_last_report(true, "14:03:09", &report),
            "마지막 정리: 14:03:09 · 128 MB 확보"
        );
        assert_eq!(
            format_last_report(false, "14:03:09", &report),
            "마지막 자동 정리: 14:03:09 · 128 MB 확보"
        );

        let partial = CleanReport {
            failed: vec!["레지스트리 캐시"],
            ..report.clone()
        };
        assert_eq!(
            format_last_report(true, "14:03:09", &partial),
            "마지막 정리: 14:03:09 · 128 MB 확보 (일부 항목 실패)"
        );

        let failed = CleanReport {
            available_before: 0,
            freed_bytes: 0,
            succeeded: vec![],
            failed: vec!["파일 캐시"],
            ..report
        };
        assert_eq!(
            format_last_report(true, "14:03:09", &failed),
            "마지막 정리: 14:03:09 · 정리 실패"
        );
    }

    #[test]
    fn scales_logical_pixels_for_dpi() {
        assert_eq!(scale_logical(480, 96), 480);
        assert_eq!(scale_logical(480, 120), 600);
        assert_eq!(scale_logical(480, 144), 720);
        assert_eq!(scale_logical(5, 120), 6);
    }

    #[test]
    fn tray_hint_follows_tray_click_setting() {
        assert!(tray_hint_text(TrayClickAction::Clean).contains("바로"));
        assert!(tray_hint_text(TrayClickAction::OpenWindow).contains("창"));
        assert!(tray_hint_text(TrayClickAction::Nothing).contains("꺼져"));
    }

    #[test]
    fn parses_latitude_and_longitude_inputs() {
        assert_eq!(parse_latitude(" 37.5665 "), Some(37.5665));
        assert_eq!(parse_latitude("37,5665"), Some(37.5665));
        assert_eq!(parse_latitude("-33.9"), Some(-33.9));
        assert_eq!(parse_latitude("90.1"), None);
        assert_eq!(parse_latitude("NaN"), None);
        assert_eq!(parse_latitude("abc"), None);
        assert_eq!(parse_latitude(""), None);
        assert_eq!(parse_longitude("126.978"), Some(126.978));
        assert_eq!(parse_longitude("-180"), Some(-180.0));
        assert_eq!(parse_longitude("181"), None);
        assert_eq!(parse_longitude("inf"), None);
    }
}
